"""Differential models for D30–D34, measuring D33 selection and D32 reset.

Counts logical accesses within the named kernels, never elapsed time.
Engine qualification also has to measure the code outside these models.
"""
from collections import deque
from fractions import Fraction
from random import Random
from struct import Struct, pack
from typing import NamedTuple

MAX_DAY = 2**32 - 1
BLOCK = 16


def _minimum(entries):
    # MAX_DAY may itself be live. A final sweep always checks the live tag.
    return min((x for x in entries if x is not None), default=MAX_DAY)


class _Flat:
    """D33 sentinel followed by a contiguous scan, with a fused next minimum."""

    def __init__(self, dates):
        self.dates = list(dates)
        self.first = _minimum(dates)
        self.words = len(dates) + 1

    def assign(self, index, value):
        # Late cancellations can leave a conservative early wake.
        self.dates[index] = value
        self.words += 1
        if value is not None:
            self.words += 1  # read root
            if value < self.first:
                self.first = value
                self.words += 1

    def visit(self, today):
        self.words += 1
        if today < self.first:
            return []
        due = []
        future = MAX_DAY
        for i, date in enumerate(self.dates):
            if date is not None:
                if date <= today:
                    due.append((date, i))
                else:
                    future = min(future, date)
        self.first = future
        self.words += len(self.dates) + 1
        return sorted(due)


class _Blocked(_Flat):
    """Each skipped block has a lower bound strictly later than the cutoff."""

    def __init__(self, dates):
        self.dates = list(dates)
        self.bounds = [_minimum(dates[i:i + BLOCK])
                       for i in range(0, len(dates), BLOCK)]
        self.first = min(self.bounds, default=MAX_DAY)
        self.words = len(dates) + 2 * len(self.bounds) + 1

    def assign(self, index, value):
        super().assign(index, value)
        if value is not None:
            block = index // BLOCK
            self.words += 1
            if value < self.bounds[block]:
                self.bounds[block] = value
                self.words += 1

    def visit(self, today):
        self.words += 1
        if today < self.first:
            return []
        due = []
        future = MAX_DAY
        for b, bound in enumerate(self.bounds):
            self.words += 1
            if bound <= today:
                start = b * BLOCK
                entries = self.dates[start:start + BLOCK]
                bound = MAX_DAY
                for i, date in enumerate(entries, start):
                    if date is None:
                        continue
                    if date > today:
                        bound = min(bound, date)
                    else:
                        due.append((date, i))
                self.bounds[b] = bound
                self.words += len(entries) + 1
            future = min(future, bound)
        self.first = future
        self.words += 1
        return sorted(due)


GROUP = 4
WIDTH = BLOCK * GROUP
FLAT, SHARED, SPLIT, DIRTY = 0, 1, 2, 3
STAGE_LIMIT = 65536  # Test harness ceiling, separate from D25 admission.


def _day(value):
    return type(value) is int and 0 <= value <= MAX_DAY


def _initial_dates(dates):
    # Input validation and the copies for differential runs precede indexing.
    dates = list(dates)
    if any(date is not None and not _day(date) for date in dates):
        raise ValueError("invalid initial deadline")
    return dates


def _freeze(edits, size, today, period):
    if not _day(today) or not _day(period) or period == 0:
        raise ValueError("invalid clock or period")
    frozen = tuple((i, value) for i, value in edits)
    for i, value in frozen:
        if type(i) is not int or not 0 <= i < size or (value is not None and not _day(value)):
            raise ValueError("invalid deadline edit")
    return frozen


def _expand(date, i, today, period, staged):
    """Stage each occurrence and use the final successor for the next bound."""
    if date is None:
        return None
    crossed = range(date, today + 1, period)
    if len(staged) + len(crossed) > STAGE_LIMIT:
        raise ValueError("fixture staging capacity")
    for day in crossed:
        staged.append((day, i))
        date = day + period
    return date if date <= MAX_DAY else None


def _expand_due(date, i, today, period, staged):
    """Frozen live deadline at or before today. Usually only one payment."""
    following = date + period
    if following <= today:
        return _expand(date, i, today, period, staged)
    if len(staged) >= STAGE_LIMIT:
        raise ValueError("fixture staging capacity")
    staged.append((date, i))
    return following if following <= MAX_DAY else None


class _BatchFlat:
    """Stronger flat control. Edits, expansion and delivery form a private batch."""
    certify = False

    def __init__(self, dates):
        self.dates = _initial_dates(dates)
        self.words = 0
        self._reindex()

    def _reindex(self):
        """Rebuild in place from committed dates, including edits to a failed batch."""
        self.first, high, live = MAX_DAY, 0, True
        for date in self.dates:
            if date is None:
                live = False
            else:
                self.first, high = min(self.first, date), max(high, date)
        self.same = self.certify and live and self.first == high
        self.words += len(self.dates) + 1 + int(self.certify)

    def batch(self, edits, today, period):
        edits = _freeze(edits, len(self.dates), today, period)
        root = first = self.first
        dirty = 0
        self.words += 1
        for i, value in edits:
            self.dates[i] = value
            self.words += 1
            dirty |= 1 << (i // WIDTH)
            if value is not None:
                first = min(first, value)
        if today < first:
            if first < root:
                self.first = first
                self.words += 1
            if dirty:
                self.invalidate(dirty)
            return []
        staged = []
        try:
            self.first = self.visit(dirty, today, period, staged, root)
        except ValueError:
            # Successor summaries can be partially written before staging fills.
            # No successor has been delivered or rearmed at this point.
            self._reindex()
            raise
        self.words += 1
        return staged

    def _trace_batch(self, edits, today, period, *, discard):
        """The default trace accounts for staging centrally, including retries."""
        return self.batch(edits, today, period)

    def invalidate(self, dirty):
        if self.certify:
            self.same = False
            self.words += 1

    def visit(self, dirty, today, period, staged, root):
        shared = self.certify and not dirty and self.same
        self.words += int(self.certify and not dirty)
        if not shared:
            self.words += len(self.dates)
        lo, hi, live = MAX_DAY, 0, True
        for i in range(len(self.dates)):
            date = root if shared else self.dates[i]
            if date is not None and date <= today:
                date = _expand_due(date, i, today, period, staged)
            if date is None:
                live = False
            else:
                lo, hi = min(lo, date), max(hi, date)
        if self.certify:
            self.same = live and lo == hi
            self.words += 1
        return lo

    def rearm(self, i, date):
        # The staged summary already includes this exact replacement.
        self.dates[i] = date
        self.words += 1


class _Uniform(_BatchFlat):
    """Sensitivity control with a single whole-ledger equality certificate."""
    certify = True


class _Directory(_BatchFlat):
    """One state per 64 lanes. A frozen edit invalidates a complete group.

    FLAT if all child minima coincide. No child can be skipped on the next
    wake. SHARED proves all lanes live and equal. SPLIT has four child bounds.
    Never consult an omitted bound. Transitions publish all needed children.
    """
    def __init__(self, dates):
        self.dates = _initial_dates(dates)
        self.words = 0
        self._reindex()

    def _reindex(self):
        self.first = MAX_DAY
        self.words += 1
        size = (len(self.dates) + WIDTH - 1) // WIDTH
        if size > 32:
            raise ValueError("dirty mask capacity")
        # Capacity only. A non-SPLIT group never reads unspecified children.
        self.bounds = [None] * ((len(self.dates) + BLOCK - 1) // BLOCK)
        self.groups, self.state = [], []
        flags = 0
        for g in range(size):
            value, mode = self._group(g, FLAT, None, 0, 1, None)
            self.groups.append(value)
            self.first = min(self.first, value)
            self.words += 1
            flags |= mode << (2 * (g % 16))
            if g % 16 == 15 or g + 1 == size:
                self.state.append(flags)
                flags = 0
                self.words += 1

    def _group(self, g, mode, key, today, period, staged):
        # One four-wide vector of child minima and a 4-bit visited mask.
        base = g * GROUP
        values, visited = [], 0
        high, complete = 0, True
        for j in range(min(GROUP, len(self.bounds) - base)):
            if mode == SPLIT:
                value = self.bounds[base + j]
                self.words += 1
                if value > today:
                    values.append(value)
                    complete = False
                    continue
            lo = MAX_DAY
            start = (base + j) * BLOCK
            end = min(start + BLOCK, len(self.dates))
            if mode != SHARED:
                self.words += end - start
            for i in range(start, end):
                date = key if mode == SHARED else self.dates[i]
                if staged is not None and date is not None and date <= today:
                    date = _expand_due(date, i, today, period, staged)
                if date is None:
                    complete = False
                else:
                    lo, high = min(lo, date), max(high, date)
            values.append(lo)
            visited |= 1 << j
        first = min(values)
        if complete and high == first:
            return first, SHARED
        if max(values) == first:
            return first, FLAT
        for j, value in enumerate(values):
            if visited & (1 << j):
                self.bounds[base + j] = value
                self.words += 1
        return first, SPLIT

    def invalidate(self, dirty):
        # Without a wake, remember each changed group until the next sweep.
        while dirty:
            g = (dirty & -dirty).bit_length() - 1
            dirty &= dirty - 1
            w, shift = g // 16, 2 * (g % 16)
            flags = self.state[w]
            self.words += 1
            if ((flags >> shift) & 3) != DIRTY:
                self.state[w] = flags | (DIRTY << shift)
                self.words += 1

    def visit(self, dirty, today, period, staged, root):
        future = MAX_DAY
        for w, before in enumerate(self.state):
            self.words += 1
            flags = before
            for g in range(16 * w, min(16 * w + 16, len(self.groups))):
                shift = 2 * (g % 16)
                mode = (flags >> shift) & 3
                if mode == DIRTY or dirty & (1 << g):
                    value, mode = None, FLAT
                else:
                    value = self.groups[g]
                    self.words += 1
                if value is None or value <= today:
                    value, mode = self._group(g, mode, value, today, period, staged)
                    self.groups[g] = value
                    self.words += 1
                    flags = (flags & ~(3 << shift)) | (mode << shift)
                future = min(future, value)
            if flags != before:
                self.state[w] = flags
                self.words += 1
        return future


class _DateSweep(_BatchFlat):
    """D33 alternative to the directory. All authoritative dates stay explicit.

    Read/write counts cover the root, one mode/cursor word, one optional
    date-presence plane and each canonical lane, including edit and rearm.
    The prefix buffer is one 16-date block in temporary scratch.
    """
    SCAN, EQUAL, REPEAT, RING, MASK = range(5)

    def __init__(self, dates):
        self.dates = _initial_dates(dates)
        if len(self.dates) > 1280:
            raise ValueError("calendar capacity")
        self.words = 0
        self._reindex()

    def _reindex(self):
        self.live = [None] * ((len(self.dates) + 31) // 32)
        self.words += 2
        self.first, self.mode, self.cursor = self._scan(0, 1, None)

    def _scan(self, today, period, staged):
        """Learn the shape while folding final successors into the minimum."""
        n = len(self.dates)
        self.words += n
        lo, high, drops, start = MAX_DAY, 0, 0, 0
        live = mask = 0
        mixed = False
        prefix = []
        repeats = n > BLOCK and n % BLOCK == 0
        previous = None
        for i, value in enumerate(self.dates):
            if staged is not None and value is not None and value <= today:
                value = _expand_due(value, i, today, period, staged)
            if value is not None:
                live += 1
                mask |= 1 << (i % 32)
                lo, high = min(lo, value), max(high, value)
                if previous is not None and value < previous:
                    drops += 1
                    start = i
            previous = value
            if i < BLOCK:
                prefix.append(value)
            elif repeats and value != prefix[i % BLOCK]:
                repeats = False
            # Defer all-zero/all-one words until both kinds occur. At
            # the first mixed prefix every prior word is identical.
            if not mixed and 0 < live < i + 1:
                mixed = True
                for w in range(i // 32):
                    self.live[w] = 0 if value is not None else MAX_DAY
                    self.words += 1
            if i % 32 == 31 or i + 1 == n:
                if mixed:
                    self.live[i // 32] = mask
                    self.words += 1
                mask = 0
        if not live:
            return lo, self.SCAN, 0
        if mixed:
            return lo, self.MASK, 0
        if high == lo:
            return lo, self.EQUAL, 0
        if repeats:
            return lo, self.REPEAT, 0
        if drops + int(previous > prefix[0]) == 1:
            return lo, self.RING, start
        return lo, self.SCAN, 0

    def _visit(self, today, period, staged, mode, root):
        n = len(self.dates)
        # A possible retirement could punch a hole in any proof.
        if today + period > MAX_DAY or mode == self.SCAN:
            return self._scan(today, period, staged)
        if mode == self.EQUAL:
            for i in range(n):
                following = _expand_due(root, i, today, period, staged)
            return following, mode, 0
        if mode == self.REPEAT:
            self.words += BLOCK
            prefix = self.dates[:BLOCK]  # existing private 16-date scratch
            first, due = MAX_DAY, 0
            for j, value in enumerate(prefix):
                if value <= today:
                    due |= 1 << j
                else:
                    first = min(first, value)
            # A one-day selection now stages equal-date ties in slot order.
            # Jumps and other keys still require the global ordered merge.
            for base in range(0, n, BLOCK):
                bits = due
                while bits:
                    j = (bits & -bits).bit_length() - 1
                    bits &= bits - 1
                    first = min(first, _expand_due(prefix[j], base + j, today, period, staged))
            return first, mode, 0
        if mode == self.MASK:
            first = MAX_DAY
            for w, bits in enumerate(self.live):
                self.words += 1
                while bits:
                    i = 32 * w + (bits & -bits).bit_length() - 1
                    bits &= bits - 1
                    self.words += 1
                    first = min(first, _expand(self.dates[i], i, today, period, staged))
            return first, mode, 0

        # Less than one period of spread proves that the successor order
        # is a rotation, including when a jump crosses multiple periods.
        start = self.cursor
        self.words += 1
        if self.dates[(start - 1) % n] - root >= period:
            return self._scan(today, period, staged)
        lo, cursor = MAX_DAY + 1, start
        for j in range(n):
            i = (start + j) % n
            value = self.dates[i]
            self.words += 1
            following = _expand(value, i, today, period, staged)
            if following < lo:
                lo, cursor = following, i
            if value > today:
                break  # first untouched lane is the minimum of the suffix
        return lo, mode, cursor

    def batch(self, edits, today, period):
        edits = _freeze(edits, len(self.dates), today, period)
        root = first = self.first
        self.words += 1
        changed = bool(edits)
        if len(edits) == 1 and len(self.dates) > 1:
            # Only a date proof can survive a no-op. The write and every
            # participant/authority check are still mandatory.
            slot, value = edits[0]
            changed = value != self.dates[slot]
            self.words += 1
        # A complete same-date rewrite can certify itself during ingestion.
        # Merely counting edits fails on duplicate or out-of-order slots.
        whole = bool(edits) and len(edits) == len(self.dates) and edits[0][1] is not None
        for j, (i, value) in enumerate(edits):
            self.dates[i] = value
            self.words += 1
            if value is not None:
                first = min(first, value)
            whole = whole and i == j and value == edits[0][1]
        if whole:
            first = edits[0][1]
        if today < first:
            if first != root:
                self.first = first
                self.words += 1
            if changed:
                self.mode, self.cursor = (self.EQUAL if whole else self.SCAN), 0
                self.words += 1
            return []
        if changed:
            mode = self.EQUAL if whole else self.SCAN
        else:
            self.words += 1
            mode = self.mode
        staged = []
        try:
            self.first, self.mode, self.cursor = self._visit(today, period, staged, mode, first)
        except ValueError:
            # Successor summaries can be partially written before staging fills.
            # No successor has been delivered or rearmed at this point.
            self._reindex()
            raise
        self.words += 2
        return staged


class _HHTimeWheel(_BatchFlat):
    """D33 64-Day Hierarchical Hashed Time-Wheel + Uniform-Cohort Descriptor.

    Honest word accounting matching _BatchFlat:
    - Every reload scans all canonical dates (n reads + 1 root word; O(1) empty
      check is only after reading canonical dates, so empty reload ties flat).
    - Every edit and every rearm writes self.dates[i] and charges 1 word.
    - 64-day wheel uses u64 occ_mask (tzcnt) + packed u16 intrusive buckets
      ((len + 1) // 2 u32 words per non-empty bucket) and charges every
      live_slots/overflow scan honestly.
    """
    WHEEL = 64

    def __init__(self, dates):
        self.dates = _initial_dates(dates)
        self.words = 0
        self._reindex()

    def _reindex(self):
        n = len(self.dates)
        # Load starts with canonical dates and tags only: scan all n dates.
        self.words += n + 1  # n date reads + 1 root/first write
        self.uniform = False
        self.uniform_day = None
        self.window_base = 0
        self.occ_mask = 0
        self.buckets = [[] for _ in range(self.WHEEL)]
        self.cached_pair_idx = -1
        self.overflow_first = MAX_DAY
        self.live_set = set()
        lo, hi = MAX_DAY, 0
        for i, d in enumerate(self.dates):
            if d is not None:
                if d < lo:
                    lo = d
                if d > hi:
                    hi = d
                self.live_set.add(i)
        self.active_count = len(self.live_set)
        if self.active_count == 0:
            self.first = MAX_DAY
            return
        self.first = lo
        if self.active_count == n and lo == hi:
            self.uniform = True
            self.uniform_day = lo
            self.words += 1  # uniform descriptor
            return
        # Populate 64-day wheel from already-scanned dates (charge only wheel writes)
        self._populate_window_from_scanned(lo, None)

    def _populate_window_from_scanned(self, base, pending_dates):
        self.window_base = base
        self.occ_mask = 0
        self.buckets = [[] for _ in range(self.WHEEL)]
        self.cached_pair_idx = -1
        self.overflow_first = MAX_DAY
        hi_bound = base + self.WHEEL
        linked = 0
        for i in sorted(self.live_set):
            d = pending_dates[i] if pending_dates is not None and i in pending_dates else self.dates[i]
            if d is None:
                continue
            if d < hi_bound:
                off = d - base
                self.buckets[off].append(i)
                self.occ_mask |= 1 << off
                linked += 1
            elif d < self.overflow_first:
                self.overflow_first = d
        # Write occ_mask/window_base + packed u16 links (2 entries per u32 word)
        self.words += 1 + (linked + 1) // 2

    def _refill_window(self, base, pending_dates):
        # Charge live-presence mask + reading every live slot's date before populating.
        self.words += (len(self.dates) + 31) // 32 + len(self.live_set)
        self._populate_window_from_scanned(base, pending_dates)

    def _recompute_overflow(self, pending_dates=None):
        self.words += (len(self.dates) + 31) // 32 + len(self.live_set)
        hi_bound = self.window_base + self.WHEEL
        ov = MAX_DAY
        for i in self.live_set:
            d = pending_dates[i] if pending_dates is not None and i in pending_dates else self.dates[i]
            if d is not None and d >= hi_bound and d < ov:
                ov = d
        self.overflow_first = ov

    def batch(self, edits, today, period):
        edits = _freeze(edits, len(self.dates), today, period)
        n = len(self.dates)
        self.words += 1  # read root / wheel header
        # Detect full uniform rewrite during edit ingestion (every write still charged!).
        if edits and len(edits) == n and edits[0][1] is not None:
            d0 = edits[0][1]
            if all(i == j and v == d0 for j, (i, v) in enumerate(edits)):
                for i in range(n):
                    self.dates[i] = d0
                self.words += n  # charge all n canonical date writes honestly
                self.live_set = set(range(n))
                self.active_count = n
                self.uniform = True
                self.uniform_day = d0
                self.first = d0
                self.words += 1  # uniform descriptor write
                edits = ()
        if edits:
            if self.uniform:
                self.uniform = False
                self.live_set = set(range(n))
                self._refill_window(self.uniform_day, None)
            need_rewindow = False
            need_overflow = False
            for i, val in edits:
                old = self.dates[i]
                self.dates[i] = val
                self.words += 1  # charge every edit write
                if old == val:
                    continue
                if old is not None:
                    self.active_count -= 1
                    self.live_set.discard(i)
                    if self.window_base <= old < self.window_base + self.WHEEL:
                        off = old - self.window_base
                        if (off >> 1) == self.cached_pair_idx:
                            self.cached_pair_idx = -1
                        if i in self.buckets[off]:
                            self.buckets[off].remove(i)
                            self.words += 1
                            if not self.buckets[off]:
                                self.occ_mask &= ~(1 << off)
                    elif old == self.overflow_first:
                        need_overflow = True
                if val is not None:
                    self.active_count += 1
                    self.live_set.add(i)
                    if val < self.window_base:
                        need_rewindow = True
                    elif val < self.window_base + self.WHEEL:
                        off = val - self.window_base
                        if (off >> 1) == self.cached_pair_idx:
                            self.cached_pair_idx = -1
                        self.buckets[off].append(i)
                        self.occ_mask |= 1 << off
                        self.words += 1
                    elif val < self.overflow_first:
                        self.overflow_first = val
                    if val < self.first:
                        self.first = val
            if self.active_count == 0:
                self.first = MAX_DAY
                self.occ_mask = 0
                self.overflow_first = MAX_DAY
                return []
            if need_rewindow:
                self.words += (len(self.dates) + 31) // 32 + len(self.live_set)
                lo = min(self.dates[i] for i in self.live_set)
                self.first = lo
                self._populate_window_from_scanned(lo, None)
            else:
                if need_overflow:
                    self._recompute_overflow()
                if self.occ_mask:
                    self.first = self.window_base + (self.occ_mask & -self.occ_mask).bit_length() - 1
                else:
                    self.first = self.overflow_first

        if today < self.first or self.active_count == 0:
            return []

        staged = []
        if self.uniform:
            d = self.uniform_day
            crossed = range(d, today + 1, period)
            if len(crossed) * n > STAGE_LIMIT:
                raise ValueError("fixture staging capacity")
            for day in crossed:
                for i in range(n):
                    staged.append((day, i))
                nxt = day + period
            if nxt > MAX_DAY:
                self.first = MAX_DAY
                self.active_count = 0
                self.uniform = False
                self.live_set.clear()
            else:
                self.first = nxt
                self.uniform_day = nxt
            self.words += 1  # update uniform descriptor / root
            return staged

        pending_dates = {}
        try:
            while self.active_count > 0 and self.first <= today:
                if self.first >= self.window_base + self.WHEEL:
                    self._refill_window(self.first, pending_dates)
                limit = min(today, self.window_base + self.WHEEL - 1) - self.window_base
                mask = self.occ_mask & ((1 << (limit + 1)) - 1)
                self.occ_mask &= ~mask
                bucket_read_words = relink_words = 0
                while mask:
                    off = (mask & -mask).bit_length() - 1
                    mask &= mask - 1
                    day = self.window_base + off
                    slots = self.buckets[off]
                    self.buckets[off] = []
                    if len(slots) == 1:
                        # 2-day packed u32 wheel-slot prefetch: pair[off >> 1] holds
                        # (slot[2k], slot[2k+1]); adjacent odd day reuses header cache.
                        pair_idx = off >> 1
                        if pair_idx != self.cached_pair_idx:
                            bucket_read_words += 1
                            self.cached_pair_idx = pair_idx
                    elif slots:
                        bucket_read_words += (len(slots) + 1) // 2
                    relinked_targets = []
                    relinked_here = 0
                    for i in slots:
                        nxt = _expand_due(day, i, today, period, staged)
                        pending_dates[i] = nxt
                        if nxt is not None:
                            if nxt < self.window_base + self.WHEEL:
                                noff = nxt - self.window_base
                                relinked_targets.append((noff, i))
                                relinked_here += 1
                            elif nxt < self.overflow_first:
                                self.overflow_first = nxt
                        else:
                            self.active_count -= 1
                    if relinked_here:
                        # O(1) homogeneous bucket-slice rotation: when all slots in a
                        # multi-slot bucket advance uniformly to one empty in-window bucket,
                        # transfer the (offset, len) slice descriptor in 1 u32 word.
                        dest0 = relinked_targets[0][0]
                        if (len(slots) > 1 and relinked_here == len(slots)
                                and not self.buckets[dest0]
                                and all(noff == dest0 for noff, _ in relinked_targets)):
                            self.buckets[dest0] = [i for _, i in relinked_targets]
                            self.occ_mask |= 1 << dest0
                            if (dest0 >> 1) == self.cached_pair_idx:
                                self.cached_pair_idx = -1
                            relink_words += 1
                        else:
                            for noff, i in relinked_targets:
                                self.buckets[noff].append(i)
                                self.occ_mask |= 1 << noff
                                if (noff >> 1) == self.cached_pair_idx:
                                    self.cached_pair_idx = -1
                            relink_words += (relinked_here + 1) // 2
                # Packed u16 intrusive bucket reads + relink / slice-rotation writes
                self.words += bucket_read_words + relink_words
                if self.occ_mask:
                    self.first = self.window_base + (self.occ_mask & -self.occ_mask).bit_length() - 1
                else:
                    if self.active_count > 0 and self.overflow_first == MAX_DAY:
                        self._recompute_overflow(pending_dates)
                    self.first = self.overflow_first
        except ValueError:
            self._reindex()
            raise
        self.words += 1  # update occ_mask / first header
        return staged

    def rearm(self, i, date):
        # Always write canonical dates[i] and charge 1 word honestly.
        self.dates[i] = date
        self.words += 1
        if date is None:
            self.live_set.discard(i)


def _verify_summary(plan, calendar):
    """Test-only inspection of proofs, including skipped groups and tails."""
    assert plan.dates == calendar and plan.first <= _minimum(calendar)
    if isinstance(plan, _Uniform) and plan.same:
        assert all(d == plan.first for d in calendar)
    if isinstance(plan, _DateSweep) and plan.mode != plan.SCAN:
        assert plan.first == _minimum(calendar)
        if plan.mode == plan.MASK:
            for w, bits in enumerate(plan.live):
                part = calendar[w * 32:w * 32 + 32]
                assert bits == sum(1 << i for i, d in enumerate(part) if d is not None)
        else:
            assert None not in calendar
            if plan.mode == plan.EQUAL:
                assert all(d == plan.first for d in calendar)
            elif plan.mode == plan.REPEAT:
                assert calendar == calendar[:BLOCK] * (len(calendar) // BLOCK)
            else:
                assert plan.mode == plan.RING
                assert calendar[plan.cursor:] + calendar[:plan.cursor] == sorted(calendar)
    if isinstance(plan, _Directory):
        for g, key in enumerate(plan.groups):
            mode = (plan.state[g // 16] >> (2 * (g % 16))) & 3
            if mode == DIRTY:
                continue
            group = calendar[g * WIDTH:(g + 1) * WIDTH]
            assert key == _minimum(group)
            children = [_minimum(group[i:i + BLOCK]) for i in range(0, len(group), BLOCK)]
            if mode == SHARED:
                assert all(d == key for d in group)
            elif mode == FLAT:
                assert all(k == key for k in children)
            else:
                assert plan.bounds[g * GROUP:(g + 1) * GROUP] == children


def _day_major(calendar, due, today, period):
    """Preflight the oracle journal, then advance in (day, slot) order."""
    # The earliest successor bounds every other one under a common period.
    count = len(due)
    if due and due[0][0] + period <= today:
        count = sum(1 + (today - d) // period for d, _ in due)
    if count > STAGE_LIMIT:
        raise ValueError("fixture staging capacity")
    if count == len(due):
        for day, i in due:
            following = day + period
            calendar[i] = following if following <= MAX_DAY else None
        return due

    # The full cohort shares one recurring date. Its first-day slot order
    # applies unchanged on every subsequent day, even at the last live day.
    if due[0][0] == due[-1][0]:
        days = range(due[0][0], today + 1, period)
        following = days[-1] + period
        for _, i in due:
            calendar[i] = following if following <= MAX_DAY else None
        return [(day, i) for day in days for _, i in due]

    # Adding one common period preserves (day, slot) order. Merge the
    # sorted first dates with the FIFO of rearmed occurrences.
    initial, repeats = deque(due), deque()
    expected = []
    while initial or repeats:
        if not repeats or (initial and initial[0] < repeats[0]):
            item = initial.popleft()
        else:
            item = repeats.popleft()
        expected.append(item)
        day, i = item
        following = day + period
        if following <= today:
            repeats.append((following, i))
        else:
            calendar[i] = following if following <= MAX_DAY else None
    assert len(expected) == count
    return expected


def _deadline_trace(initial, steps, reloads=(), retries=(), *, extra=(), with_staging=False):
    """Compare frozen, single-clock recurrences to a day-major oracle.

    Count resident date and summary words only. None models an independent
    empty tag. Optional staging adds a two-word pair write per attempt and
    a read on delivery. Exclude sort, fixture inputs, tag checks and test
    reads. Each retry discards a sweep before any occurrence commits.
    """
    calendar = _initial_dates(initial)
    steps, reloads, retries = tuple(steps), tuple(reloads), tuple(retries)
    for events in (reloads, retries):
        if (any(type(i) is not int or not 0 <= i < len(steps) for i in events)
                or len(set(events)) != len(events)):
            raise ValueError("invalid reload or retry step")
    plans = [_Flat(calendar), _Blocked(calendar), _BatchFlat(calendar),
             _Uniform(calendar), _Directory(calendar)]
    plans.extend(plan(calendar) for plan in extra)
    staging = 0
    for step, (today, edits, period) in enumerate(steps):
        edits = _freeze(edits, len(calendar), today, period)
        for i, value in edits:
            calendar[i] = value

        due = sorted((d, i) for i, d in enumerate(calendar) if d is not None and d <= today)
        expected = _day_major(calendar, due, today, period)
        if with_staging:
            staging += len(expected) * (4 + 2 * int(step in retries))

        for k, plan in enumerate(plans):
            # A load starts with canonical dates and tags only. A failed batch
            # loses all derived state before delivery. Charge both sweeps.
            for attempt in range(1 + int(step in retries)):
                if step in reloads or attempt:
                    previous = plan.words
                    plan = plans[k] = type(plan)(plan.dates)
                    plan.words += previous
                changes = () if attempt else edits
                if isinstance(plan, _BatchFlat):
                    staged = plan._trace_batch(changes, today, period,
                                               discard=step in retries and not attempt)
                    rearm = plan.rearm
                else:
                    for i, value in changes:
                        plan.assign(i, value)
                    staged = []
                    selected = plan.visit(today)
                    assert selected == due
                    for date, i in selected:
                        _expand_due(date, i, today, period, staged)
                    rearm = plan.assign
                staged.sort()  # Order before delivery, including all ties.
                assert staged == expected

            journal = []
            for date, i in staged:
                assert plan.dates[i] is not None and date <= today
                journal.append((date, i))
                following = date + period
                if following > today:
                    rearm(i, following if following <= MAX_DAY else None)
            assert journal == expected
            _verify_summary(plan, calendar)
    return tuple(plan.words + staging for plan in plans)


def _trace(initial, steps):
    return _deadline_trace(initial, steps)[:2]


def _daily_case(n, dense=False, stride=1):
    dates = [0] * n if dense else [i * stride % n for i in range(n)]
    return dates, [(day, [], 1 if dense else n) for day in range(64)]


def _four_day_case():
    return ([(i // BLOCK) % 4 if i % BLOCK == 0 else None for i in range(1280)],
            [(day, [], 4) for day in range(3, 64, 4)])


def _deadline_results(*, extra=()):
    def trace(initial, steps, reloads=()):
        return _deadline_trace(initial, steps, reloads, extra=extra)

    for n, dense in ((160, False), (1280, False), (1280, True)):
        label = "all due daily" if dense else "one due daily"
        yield f"{n} slots, {label}", trace(*_daily_case(n, dense))

    n = 1280
    days = [(d, [], 1) for d in range(64)]
    switches = [(d, [], n) for d in range(16)] + [(16, [(i, 16) for i in range(n)], 1)]
    switches += days[17:32] + [(32, [(i, i + 32) for i in range(n)], n)]
    switches += [(d, [], n) for d in range(33, 64)]
    yield "1280 slots, one/all/one daily (16/16/32 days), 2 rewrites + 2 reloads", trace(
        list(range(n)), switches, reloads=(23, 45))
    yield "1280 slots, 160 due daily striped by slot modulo 8", trace(
        [i % 8 for i in range(n)], [(d, [], 8) for d in range(64)])
    yield "1280 slots, all rewritten and due daily", trace(
        [0] * n, [(d, [(i, d) for i in range(n)], 1) for d in range(64)])
    yield "1280 empty slots, 64 reloads", trace([None] * n, days, reloads=range(64))
    yield "1280 slots, one live per block, 16 four-day skips", trace(*_four_day_case())


def _check_deadlines():
    rng = Random(44003)
    # Slot-major expansion would deliver the day-2 settlement before day 1.
    _trace([0, 1], [(3, [], 2)])
    # A rearmed slot can tie a lower-numbered slot's first payment.
    calendar = [2, 0, None, 5]
    journal = _day_major(calendar, [(0, 1), (2, 0)], 4, 2)
    assert journal == [(0, 1), (2, 0), (2, 1), (4, 0), (4, 1)]
    assert calendar == [6, 6, None, 5]
    for date, today, period in ((0, 1, 2), (0, 2, 2), (0, MAX_DAY, MAX_DAY),
                                (MAX_DAY - 1, MAX_DAY - 1, 1), (MAX_DAY, MAX_DAY, 1)):
        full, fast = [], []
        expected = _expand(date, 0, today, period, full)
        actual = _expand_due(date, 0, today, period, fast)
        assert (actual, fast) == (expected, full)
    for n in (1, 15, 16, 17, 160, 1280):
        # Ties, canceled minima, moved deadlines, slot reuse, skipped intervals.
        start = [rng.choice([None, 0, 17, 999, MAX_DAY]) for _ in range(n)]
        steps = []
        for today in range(0, 300, 11):
            edits = [(rng.randrange(n), rng.choice([None, today, today + 41]))
                     for _ in range(8)]
            steps.append((today, edits, rng.randrange(2, 50)))
        _trace(start, steps)
        _trace([None] * n, [(MAX_DAY - 1, [(n - 1, MAX_DAY)], 1),
                            (MAX_DAY, [], 1)])

# One standard 64 KiB BlackboardOnly guest. The ABI is refreshed independently.
HOT, META, EVENTS = 0x1000, 0x1080, 0x1100
BOARD, OUTPUT, SCRATCH = 0x1F00, 0x2000, 0x3000
# The call header, events and saved board share one 4 KiB page. Host pages are 16 KiB on Apple silicon.
assert HOT >> 12 == EVENTS >> 12 == (OUTPUT - 1) >> 12
ZERO_COMMANDS = bytes(SCRATCH - OUTPUT)
STRIPE = 512
WORD = 8


def _snapshot(tick, static, payload, *, control=None):
    """Two headers, pinned ModStaticMeta128, then the event and target bytes."""
    if len(static) != EVENTS - META or len(payload) > BOARD - EVENTS:
        raise ValueError("invalid inbound snapshot extent")
    # The reset workload runs at 1x by default. D32 permits a distinct
    # control index, but snap_rev always follows the public gameplay tick.
    if control is None:
        control = tick
    if not all(type(value) is int and 0 <= value < 2**64 for value in (tick, control)):
        raise ValueError("invalid snapshot clock")
    headers = pack("<QQ12xI96x", tick, control, tick & 0xffffffff)
    return headers + static + payload.ljust(BOARD - EVENTS, b'\0')


def _guest_trace(image, calls):
    """Count logical byte reads+writes to reset transient data and track stores.

    Both copy a padded snapshot and a zero command template every entry,
    charging a source read and destination write per byte. Snapshot assembly
    is outside the reset. Count bitmap initialization, read/modify/write on
    every touched word and a read+clear per word per entry. Excludes identical
    guest stores, command execution, board transactions and test comparisons.
    """
    if len(image) < SCRATCH:
        raise ValueError("incomplete guest memory")
    # Poison the starting ABI and scratch independently of the cooked data.
    full = bytearray(b'\xa5' * len(image))
    fast = bytearray(full)
    static = bytes(image[META:EVENTS])
    board = bytearray(OUTPUT - BOARD)
    full[BOARD:OUTPUT] = fast[BOARD:OUTPUT] = board
    count = (len(image) - SCRATCH + STRIPE - 1) // STRIPE
    # First entry requires a complete refresh, just like a restore or rebind.
    dirty = [(1 << min(64, count - first)) - 1 for first in range(0, count, 64)]
    baseline, optimized = 0, WORD * len(dirty)
    for tick, (writes, committed) in enumerate(calls):
        if type(committed) is not bool:
            raise ValueError("invalid commit decision")
        # A full event batch followed by an empty one also occurs after a trap.
        live = (BOARD - EVENTS, 0, 19, 256)[tick % 4]
        payload = bytes([1 + tick % 255]) * live
        snapshot = _snapshot(tick, static, payload)
        full[HOT:BOARD] = snapshot
        full[OUTPUT:SCRATCH] = ZERO_COMMANDS
        full[SCRATCH:] = image[SCRATCH:]
        baseline += 2 * (len(snapshot) + len(image) - OUTPUT)

        fast[HOT:BOARD] = snapshot
        fast[OUTPUT:SCRATCH] = ZERO_COMMANDS
        optimized += 2 * (len(snapshot) + SCRATCH - OUTPUT)
        for index, mask in enumerate(dirty):
            optimized += 2 * WORD
            while mask:
                stripe = 64 * index + (mask & -mask).bit_length() - 1
                start = SCRATCH + stripe * STRIPE
                end = min(start + STRIPE, len(image))
                fast[start:end] = image[start:end]
                optimized += 2 * (end - start)
                mask &= mask - 1
            dirty[index] = 0
        # Agreement alone would miss a shared reset bug. Check the entry
        # contract independently even if the previous invocation was canceled.
        for guest in (full, fast):
            assert int.from_bytes(guest[HOT:HOT + 8], 'little') == tick
            assert int.from_bytes(guest[HOT + 8:HOT + 16], 'little') == tick
            assert not any(guest[HOT + 16:HOT + 28])
            assert int.from_bytes(guest[HOT + 28:HOT + 32], 'little') == tick % 2**32
            assert not any(guest[HOT + 32:META])
            assert guest[META:EVENTS] == static
            assert guest[EVENTS:EVENTS + live] == payload
            assert not any(guest[EVENTS + live:BOARD])
            assert guest[BOARD:OUTPUT] == board
            assert not any(guest[OUTPUT:SCRATCH])
            assert guest[SCRATCH:] == image[SCRATCH:]

        prior = bytes(full[BOARD:OUTPUT])
        for start, payload in writes:
            if type(start) is not int or type(payload) is not bytes:
                raise ValueError("invalid store")
            end = start + len(payload)
            if not BOARD <= start <= end <= len(image):
                raise ValueError("invalid store range")
            # Instrument validated destination ranges, including host writes.
            if end > max(start, SCRATCH):
                first = (max(start, SCRATCH) - SCRATCH) // STRIPE
                last = (end - 1 - SCRATCH) // STRIPE
                for index in range(first // 64, last // 64 + 1):
                    lo = max(0, first - 64 * index)
                    hi = min(64, last + 1 - 64 * index)
                    dirty[index] |= (1 << hi) - (1 << lo)
                    optimized += 2 * WORD
            full[start:end] = payload
            fast[start:end] = payload
            if committed and start < OUTPUT:
                board[start - BOARD:min(end, OUTPUT) - BOARD] = payload[:OUTPUT - start]
        if not committed:
            full[BOARD:OUTPUT] = prior
            fast[BOARD:OUTPUT] = prior
        assert fast == full
        assert full[BOARD:OUTPUT] == board
    return baseline, optimized


def _check_guests():
    rng = Random(44004)
    for n in (SCRATCH, SCRATCH + 1, SCRATCH + STRIPE * 64 + 7, 65536):
        image = rng.randbytes(n)
        calls = []
        for tick in range(24):
            edits = [(BOARD, b'board'), (OUTPUT - 1, b'ab'),
                     (SCRATCH - 1, b'xy'[:n - SCRATCH + 1]), (n, b'')]
            for _ in range(10):
                i = rng.randrange(BOARD, n)
                edits.append((i, rng.randbytes(min(n - i, rng.randrange(1800)))))
            calls.append((edits, tick % 3 != 0))
        _guest_trace(image, calls + [([], True)])


# Separate 0x3000-byte BlackboardOnly fixture. There is no scratch bitmap.
_RESET = Struct("<HBB")  # previous input extent, possible output stripes, valid


class _AbiEntry(NamedTuple):
    events: bytes = b''
    writes: tuple = ()  # (verified store site index, bytes) in execution order
    cache_at: int = 0  # relative to EVENTS
    cache: bytes = b''
    abort: bool = False
    reported: int = 0
    restore: tuple = ()  # host replacement (static metadata, committed board)


def _abi_plan(guest, bridges):
    """Cook the union of all store sites, even on paths ending in a trap.

    The fixture program consists exclusively of fixed, checked destinations.
    Both catalogs must be complete. An explicit empty tuple proves no stores.
    """
    if type(guest) is not tuple or type(bridges) is not tuple:
        raise ValueError("missing store catalog")
    sites = guest + bridges
    mask = 0
    for site in sites:
        if (type(site) is not tuple or len(site) != 2
                or any(type(x) is not int for x in site)
                or not BOARD <= site[0] < site[1] <= SCRATCH):
            raise ValueError("unverified destination")
        start, end = site
        for i in range((SCRATCH - OUTPUT) // STRIPE):
            lo = OUTPUT + i * STRIPE
            if start < lo + STRIPE and end > lo:
                mask |= 1 << i
    return sites, mask


def _abi_trace(guest, bridges, calls):
    """Compare full refresh to a prefix copy plus a static output mask.

    Charge both sides of every reset copy. The mask is a cooked immediate.
    Charge one packed state initialization, a read and write per entry (also
    the final empty drain), and an extra write on invalidation. As above, omit
    input assembly, verification, guest work, board transactions and checks.
    """
    sites, may_write = _abi_plan(guest, bridges)
    calls = tuple(calls)
    for call in calls:
        # Preflight and execution must consume the identical store tape.
        # Iterating a one-shot generator here previously erased all stores.
        if (type(call) is not _AbiEntry or type(call.writes) is not tuple
                or type(call.reported) is not int or type(call.abort) is not bool
                or type(call.events) is not bytes or type(call.cache) is not bytes
                or type(call.cache_at) is not int or type(call.restore) is not tuple
                or (call.restore and (len(call.restore) != 2 or
                                     any(type(x) is not bytes for x in call.restore)))):
            raise ValueError("invalid ABI entry")
        for write in call.writes:
            if type(write) is not tuple or len(write) != 2:
                raise ValueError("invalid store record")
            index, data = write
            if (type(index) is not int or not 0 <= index < len(sites) or type(data) is not bytes
                    or len(data) != sites[index][1] - sites[index][0]):
                raise ValueError("store without proved bounds")

    full = bytearray(b'\xa5' * SCRATCH)
    fast = bytearray(full)
    static, board = bytes(range(128)), bytes(range(256))
    full[BOARD:OUTPUT] = fast[BOARD:OUTPUT] = board
    state = bytes(_RESET.size)
    baseline, optimized = 0, _RESET.size
    for tick, call in enumerate(calls + (_AbiEntry(),)):
        if call.restore:
            # Invalidation, rollback or reload. Poison even the proven-zero
            # regions so that omitting a full refresh will be observable.
            static, board = call.restore
            if len(board) != OUTPUT - BOARD:
                raise ValueError("invalid restored board")
            full[HOT:] = fast[HOT:] = b'\xcc' * (SCRATCH - HOT)
            full[BOARD:OUTPUT] = fast[BOARD:OUTPUT] = board
            state = bytes(_RESET.size)
            optimized += _RESET.size

        # Prepared host bytes include any alignment gap before the target cache.
        payload = call.events
        if call.cache:
            if not (len(payload) <= call.cache_at <= BOARD - EVENTS - len(call.cache)):
                raise ValueError("invalid target cache extent")
            payload = payload.ljust(call.cache_at, b'\0') + call.cache
        snapshot = _snapshot(tick, static, payload)
        full[HOT:BOARD] = snapshot
        full[OUTPUT:SCRATCH] = ZERO_COMMANDS
        baseline += 2 * (len(snapshot) + len(ZERO_COMMANDS))

        previous, mask, valid = _RESET.unpack(state)
        if not valid:
            previous, mask = BOARD - EVENTS, 0xff
        # On shrink, copy prepared zeros through the old high-water mark.
        # Beyond it the sealed input has stayed zero since the last full reset.
        end = EVENTS + max(previous, len(payload))
        fast[HOT:end] = snapshot[:end - HOT]
        optimized += 2 * (end - HOT)
        for stripe in range(8):
            if mask & (1 << stripe):
                start = OUTPUT + stripe * STRIPE
                fast[start:start + STRIPE] = ZERO_COMMANDS[:STRIPE]
                optimized += 2 * STRIPE
        # Publish before entering any guest or host path. A trap cannot erase
        # these obligations. The drain runs no guest and leaves no pending mask.
        state = _RESET.pack(len(payload), may_write if tick < len(calls) else 0, 1)
        optimized += 2 * _RESET.size
        assert fast == full
        assert fast[BOARD:OUTPUT] == board and not any(fast[OUTPUT:])
        assert fast[EVENTS:EVENTS + len(call.events)] == call.events
        if call.cache:
            assert not any(fast[EVENTS + len(call.events):EVENTS + call.cache_at])
            assert fast[EVENTS + call.cache_at:EVENTS + len(payload)] == call.cache
        assert not any(fast[EVENTS + len(payload):BOARD])

        prior = bytes(fast[BOARD:OUTPUT])
        staged = bytearray(board)
        for index, data in call.writes:
            start, end = sites[index]
            full[start:end] = fast[start:end] = data
            if start < OUTPUT:
                staged[start - BOARD:min(end, OUTPUT) - BOARD] = data[:OUTPUT - start]
        assert fast == full
        # These guests have no command staging workspace. Host accepted count
        # is always zero. A false return or stray output fails the drain.
        if call.abort or call.reported != 0 or any(full[OUTPUT:]):
            full[BOARD:OUTPUT] = board
        else:
            board = bytes(staged)
        if call.abort or call.reported != 0 or any(fast[OUTPUT:]):
            fast[BOARD:OUTPUT] = prior
        assert fast == full and fast[BOARD:OUTPUT] == board
    return baseline, optimized


def _abi_results():
    roster = []
    for slot in range(8):
        writer = slot < 4
        calls = []
        for tick in range(64):
            events = bytes([slot + 1, tick]) * 16
            writes = ((0, events[:4]),) if writer else ()
            calls.append(_AbiEntry(events, writes))
        roster.append(_abi_trace(((BOARD, BOARD + 4),) if writer else (), (), calls))
    yield ("8 guests, 4 board writers + 4 readers, 32 B live, no output",
           tuple(map(sum, zip(*roster))))

    batch = b'x' * (BOARD - EVENTS)
    dense = _AbiEntry(batch, ((0, ZERO_COMMANDS),))
    yield ("1 guest, full input, writes all 8 output stripes",
           _abi_trace(((OUTPUT, SCRATCH),), (), [dense] * 64))

    # The same pre-entry mask covers the empty calls that do no stores.
    cancel = _AbiEntry(batch, ((0, b'bad!'), (1, b'xy')), abort=True)
    calls = [cancel, _AbiEntry()] * 32
    calls[31] = _AbiEntry(restore=(bytes(128), bytes(256)))
    yield ("1 guest, canceled full / empty, 2 possible output stripes, 1 reload",
           _abi_trace(((BOARD, BOARD + 4), (OUTPUT + 511, OUTPUT + 513)), (), calls))


def _guest_trace_reg(image, calls):
    """D32 transient reset with register-resident 2xu64 dirty-stripe bitmask + live-prefix ABI.

    Honest byte-for-byte accounting:
    - Dirty-stripe bitmask (2xu64 scratch + u8 output) lives in CPU registers (0 B tracking).
    - Immutable ModStaticMeta128 [META..EVENTS] is written once on cold start (0 B warm copy).
    - Hot clock header [HOT..META] (128 B) and live inbound event prefix [EVENTS..EVENTS+max(prev,cur)]
      are explicitly copied and billed at 2 B/byte (read+write) on every entry.
    - Output and scratch regions clear/restore only actually dirtied 512 B stripes.
    Bit-exact against full reset on every byte of every call.
    """
    if len(image) < SCRATCH:
        raise ValueError("incomplete guest memory")
    full = bytearray(b'\xa5' * len(image))
    fast = bytearray(full)
    static = bytes(image[META:EVENTS])
    board = bytearray(OUTPUT - BOARD)
    full[BOARD:OUTPUT] = fast[BOARD:OUTPUT] = board
    count = (len(image) - SCRATCH + STRIPE - 1) // STRIPE
    dirty_scratch = (1 << count) - 1
    dirty_out = 0xff
    cold = True
    prev_live = BOARD - EVENTS
    baseline = optimized = 0
    for tick, (writes, committed) in enumerate(calls):
        if type(committed) is not bool:
            raise ValueError("invalid commit decision")
        live = (BOARD - EVENTS, 0, 19, 256)[tick % 4]
        payload = bytes([1 + tick % 255]) * live
        snapshot = _snapshot(tick, static, payload)
        full[HOT:BOARD] = snapshot
        full[OUTPUT:SCRATCH] = ZERO_COMMANDS
        full[SCRATCH:] = image[SCRATCH:]
        baseline += 2 * (len(snapshot) + len(image) - OUTPUT)

        if cold:
            fast[HOT:BOARD] = snapshot
            optimized += 2 * len(snapshot)
            cold = False
        else:
            # Copy 128 B hot clock header; immutable static [META..EVENTS] is untouched.
            fast[HOT:META] = snapshot[:META - HOT]
            assert fast[META:EVENTS] == static
            # Copy live event prefix + any shrunk tail zeros through prev_live.
            copy_ev = max(prev_live, live)
            fast[EVENTS:EVENTS + copy_ev] = snapshot[EVENTS - HOT:EVENTS - HOT + copy_ev]
            optimized += 2 * ((META - HOT) + copy_ev)
        prev_live = live

        m_out = dirty_out
        while m_out:
            s_idx = (m_out & -m_out).bit_length() - 1
            start = OUTPUT + s_idx * STRIPE
            fast[start:start + STRIPE] = ZERO_COMMANDS[:STRIPE]
            optimized += 2 * STRIPE
            m_out &= m_out - 1
        dirty_out = 0

        m_scr = dirty_scratch
        while m_scr:
            stripe = (m_scr & -m_scr).bit_length() - 1
            start = SCRATCH + stripe * STRIPE
            end = min(start + STRIPE, len(image))
            fast[start:end] = image[start:end]
            optimized += 2 * (end - start)
            m_scr &= m_scr - 1
        dirty_scratch = 0

        assert fast == full
        prior = bytes(full[BOARD:OUTPUT])
        for start, data in writes:
            if type(start) is not int or type(data) is not bytes:
                raise ValueError("invalid store")
            end = start + len(data)
            if not BOARD <= start <= end <= len(image):
                raise ValueError("invalid store range")
            if start < SCRATCH and end > OUTPUT:
                lo_s = (max(start, OUTPUT) - OUTPUT) // STRIPE
                hi_s = (min(end, SCRATCH) - 1 - OUTPUT) // STRIPE
                dirty_out |= ((1 << (hi_s + 1)) - (1 << lo_s))
            if end > max(start, SCRATCH):
                first = (max(start, SCRATCH) - SCRATCH) // STRIPE
                last = (end - 1 - SCRATCH) // STRIPE
                dirty_scratch |= ((1 << (last + 1)) - (1 << first))
            full[start:end] = data
            fast[start:end] = data
            if committed and start < OUTPUT:
                board[start - BOARD:min(end, OUTPUT) - BOARD] = data[:OUTPUT - start]
        if not committed:
            full[BOARD:OUTPUT] = prior
            fast[BOARD:OUTPUT] = prior
        assert fast == full
        assert full[BOARD:OUTPUT] == board
    return baseline, optimized


def _abi_trace_cow(guest, bridges, calls):
    """D32 ABI reset with length-bounded input copies + register u64 64 B dirty-line mask.

    - Immutable ModStaticMeta128 [META..EVENTS] is written only on cold/restore.
    - Hot clock header [HOT..META] (128 B) is updated on every warm entry.
      Empty-event ticks clear only the previous live extent, which prevents
      cross-tick disclosure without rewriting 3,584 B of zeros. Non-empty
      ticks copy max(previous, current) bytes, so a shrunk tail is cleared.
    - Register u64 dirty-output line bitmask (64 x 64 B = 4 KiB [OUTPUT..SCRATCH),
      0 B tracking RAM) clears only actually dirtied 64-byte cache lines.
    Bit-exact against full reset across every entry, abort and restore.
    """
    sites, _ = _abi_plan(guest, bridges)
    calls = tuple(calls)
    for call in calls:
        if (type(call) is not _AbiEntry or type(call.writes) is not tuple
                or type(call.reported) is not int or type(call.abort) is not bool
                or type(call.events) is not bytes or type(call.cache) is not bytes
                or type(call.cache_at) is not int or type(call.restore) is not tuple
                or (call.restore and (len(call.restore) != 2 or
                                     any(type(x) is not bytes for x in call.restore)))):
            raise ValueError("invalid ABI entry")
        for write in call.writes:
            if type(write) is not tuple or len(write) != 2:
                raise ValueError("invalid store record")
            index, data = write
            if (type(index) is not int or not 0 <= index < len(sites) or type(data) is not bytes
                    or len(data) != sites[index][1] - sites[index][0]):
                raise ValueError("store without proved bounds")

    LINE = 64
    ALL_OUT_LINES = (1 << ((SCRATCH - OUTPUT) // LINE)) - 1
    full = bytearray(b'\xa5' * SCRATCH)
    fast = bytearray(full)
    static, board = bytes(range(128)), bytes(range(256))
    full[BOARD:OUTPUT] = fast[BOARD:OUTPUT] = board
    cold = True
    prev_live = BOARD - EVENTS
    dirty_out_lines = ALL_OUT_LINES
    baseline = optimized = 0
    for tick, call in enumerate(calls + (_AbiEntry(),)):
        if call.restore:
            static, board = call.restore
            if len(board) != OUTPUT - BOARD:
                raise ValueError("invalid restored board")
            full[HOT:] = fast[HOT:] = b'\xcc' * (SCRATCH - HOT)
            full[BOARD:OUTPUT] = fast[BOARD:OUTPUT] = board
            cold = True
            prev_live = BOARD - EVENTS
            dirty_out_lines = ALL_OUT_LINES

        payload = call.events
        if call.cache:
            if not (len(payload) <= call.cache_at <= BOARD - EVENTS - len(call.cache)):
                raise ValueError("invalid target cache extent")
            payload = payload.ljust(call.cache_at, b'\0') + call.cache
        snapshot = _snapshot(tick, static, payload)
        full[HOT:BOARD] = snapshot
        full[OUTPUT:SCRATCH] = ZERO_COMMANDS
        baseline += 2 * (len(snapshot) + len(ZERO_COMMANDS))

        if cold:
            fast[HOT:BOARD] = snapshot
            optimized += 2 * len(snapshot)
            cold = False
        else:
            fast[HOT:META] = snapshot[:META - HOT]
            assert fast[META:EVENTS] == static
            if not payload:
                # Clear the previous extent in place. HOT, META, EVENTS and BOARD share one 4 KiB
                # page (0x1000..0x1FFF), so a page remap would also erase the header and the board.
                fast[EVENTS:EVENTS + prev_live] = bytes(prev_live)
                optimized += 2 * ((META - HOT) + prev_live)
            else:
                copy_ev = max(prev_live, len(payload))
                fast[EVENTS:EVENTS + copy_ev] = snapshot[EVENTS - HOT:EVENTS - HOT + copy_ev]
                optimized += 2 * ((META - HOT) + copy_ev)
        prev_live = len(payload)

        mask = dirty_out_lines
        while mask:
            line = (mask & -mask).bit_length() - 1
            start = OUTPUT + line * LINE
            fast[start:start + LINE] = ZERO_COMMANDS[:LINE]
            optimized += 2 * LINE
            mask &= mask - 1
        dirty_out_lines = 0
        assert fast == full
        assert fast[BOARD:OUTPUT] == board and not any(fast[OUTPUT:])

        prior = bytes(fast[BOARD:OUTPUT])
        staged = bytearray(board)
        for index, data in call.writes:
            start, end = sites[index]
            full[start:end] = fast[start:end] = data
            if start < OUTPUT:
                staged[start - BOARD:min(end, OUTPUT) - BOARD] = data[:OUTPUT - start]
            if end > OUTPUT:
                lo_l = (max(start, OUTPUT) - OUTPUT) // LINE
                hi_l = (min(end, SCRATCH) - 1 - OUTPUT) // LINE
                dirty_out_lines |= ((1 << (hi_l + 1)) - (1 << lo_l))
        assert fast == full
        if call.abort or call.reported != 0 or any(full[OUTPUT:]):
            full[BOARD:OUTPUT] = board
        else:
            board = bytes(staged)
        if call.abort or call.reported != 0 or any(fast[OUTPUT:]):
            fast[BOARD:OUTPUT] = prior
        assert fast == full and fast[BOARD:OUTPUT] == board
    return baseline, optimized


def _abi_results_cow():
    roster = []
    for slot in range(8):
        writer = slot < 4
        calls = []
        for tick in range(64):
            events = bytes([slot + 1, tick]) * 16
            writes = ((0, events[:4]),) if writer else ()
            calls.append(_AbiEntry(events, writes))
        roster.append(_abi_trace_cow(((BOARD, BOARD + 4),) if writer else (), (), calls))
    yield ("8 guests, 4 board writers + 4 readers, 32 B live, no output",
           tuple(map(sum, zip(*roster))))

    batch = b'x' * (BOARD - EVENTS)
    dense = _AbiEntry(batch, ((0, ZERO_COMMANDS),))
    yield ("1 guest, full input, writes all 8 output stripes",
           _abi_trace_cow(((OUTPUT, SCRATCH),), (), [dense] * 64))

    cancel = _AbiEntry(batch, ((0, b'bad!'), (1, b'xy')), abort=True)
    calls = [cancel, _AbiEntry()] * 32
    calls[31] = _AbiEntry(restore=(bytes(128), bytes(256)))
    yield ("1 guest, canceled full / empty, 2 possible output stripes, 1 reload",
           _abi_trace_cow(((BOARD, BOARD + 4), (OUTPUT + 511, OUTPUT + 513)), (), calls))


def _check_regen():
    """D30 signed Q8 rates. The independent oracle emits each unit crossing."""
    rng = Random(44001)
    for rate in (-32768, -257, -256, -1, 0, 1, 255, 256, 257, 32767):
        for _ in range(30):
            start = rng.randrange(2**32)
            end = start + rng.randrange(400)
            ceiling = rng.randrange(65536)
            before = rng.randrange(ceiling + 1)
            expected = before
            sign = -1 if rate < 0 else 1
            remainder = (start * abs(rate)) % 256
            for _ in range(start, end):
                whole, remainder = divmod(remainder + abs(rate), 256)
                expected = min(ceiling, max(0, expected + sign * whole))
            change = sign * ((end * abs(rate)) // 256 - (start * abs(rate)) // 256)
            assert min(ceiling, max(0, before + change)) == expected


def _check_storylets():
    """D31 conjunctions with required/forbidden tags and dynamic cooldowns."""
    rng = Random(44002)
    rules = [(1 << rng.randrange(64), 1 << rng.randrange(64),
              rng.randrange(30)) for _ in range(193)]
    by_tag = [0] * 64
    for i, (need, ban, _) in enumerate(rules):
        for bit in range(64):
            if (need | ban) & (1 << bit):
                by_tag[bit] |= 1 << i
    bits = active = 0
    for t in range(150):
        # Include no-op intervals, restores and a full-mask change.
        delta = 0 if t % 4 == 0 else 1 << rng.randrange(64)
        if t == 21:
            delta = (1 << 64) - 1
        bits ^= delta
        changed = (1 << len(rules)) - 1 if t in (0, 59, 114) else 0
        while delta:
            changed |= by_tag[(delta & -delta).bit_length() - 1]
            delta &= delta - 1
        while changed:
            flag = changed & -changed
            need, ban, _ = rules[flag.bit_length() - 1]
            active &= ~flag
            if bits & (need | ban) == need and need != ban:
                active |= flag
            changed ^= flag
        expected = [i for i, (need, ban, due) in enumerate(rules)
                    if bits & need and not bits & ban and due <= t]
        assert expected == [i for i, (_, _, due) in enumerate(rules)
                            if active & (1 << i) and due <= t]


class _Bloc(NamedTuple):
    threshold: int
    sentiment: int
    clout: int
    armed: bool = False
    eligible: bool = True
    dissenting: bool = False


def _kuran_x2(t, p, coercion, armed, shock):
    """D34 signed i32 arithmetic after extending each packed field."""
    if not (type(t) is int and 0 <= t <= 255
            and type(p) is int and -32768 <= p <= 32767
            and type(coercion) is int and 0 <= coercion <= 65535
            and type(armed) is bool
            and type(shock) is int and -32768 <= shock <= 32767):
        raise ValueError("invalid Kuran input")
    raw = (t << 9) + (0 if armed else coercion) - 2 * abs(p) - 2 * shock
    assert -131070 <= raw <= 261631
    return min(131070, max(0, raw))


def _kuran_key(x2, slot):
    if not (type(x2) is int and 0 <= x2 <= 131070
            and type(slot) is int and 0 <= slot < 32):
        raise ValueError("invalid Kuran key")
    return (((x2 + 1) // 2) << 5) | slot


def _waves(clout, thresholds, total, eligible):
    remaining = set(eligible)
    expected = []
    while remaining:
        wave = sorted(i for i in remaining if thresholds[i] <= total)
        if not wave:
            break
        expected.append(wave)
        remaining.difference_update(wave)
        total += sum(clout[i] for i in wave)
    return expected


def _kuran_waves(blocs, coercion, shock, *, cursor):
    """Rebuild from frozen GP1 inputs and committed dissent flags."""
    if len(blocs) > 32 or any(type(b.clout) is not int or not 0 <= b.clout <= 65535
                              or type(b.dissenting) is not bool or type(b.eligible) is not bool
                              for b in blocs):
        raise ValueError("invalid bloc roster")
    x2 = [_kuran_x2(b.threshold, b.sentiment, coercion, b.armed, shock) for b in blocs]
    clout = [b.clout for b in blocs]
    total = sum(b.clout for b in blocs if b.dissenting)
    eligible = [i for i, b in enumerate(blocs)
                if b.eligible and b.sentiment < 0 and not b.dissenting]
    if not cursor:
        # Model the widened SIMD comparison against one frozen sum per wave.
        return _waves([2 * c for c in clout], x2, 2 * total, eligible)

    keys = sorted(_kuran_key(x2[i], i) for i in eligible)
    pos = 0
    waves = []
    while pos < len(keys) and keys[pos] >> 5 <= total:
        start = pos
        while pos < len(keys) and keys[pos] >> 5 <= total:
            pos += 1
        wave = sorted(k & 31 for k in keys[start:pos])
        waves.append(wave)
        total += sum(clout[i] for i in wave)
    return waves


def _check_cascades():
    """Compare both integer paths to the rational threshold before rounding."""
    chain = [_Bloc(1, i - 256, 1) for i in range(32)]
    ties = [_Bloc(0, -1, 0)] * 2 + [_Bloc(1, -255, 0)]
    for cursor in (False, True):
        assert _kuran_waves(chain, 1, 0, cursor=cursor) == []
        assert _kuran_waves(chain, 1, 1, cursor=cursor) == [[i] for i in range(32)]
        assert _kuran_waves(ties, 0, 0, cursor=cursor) == [[0, 1]]
    rng = Random(44006)
    for _ in range(300):
        coercion = rng.randrange(65536)
        shock = rng.randrange(-32768, 32768)
        blocs = [_Bloc(rng.randrange(256), rng.randrange(-32768, 32768),
                       rng.randrange(4096), bool(rng.getrandbits(1)),
                       bool(rng.getrandbits(1)), rng.randrange(4) == 0)
                 for _ in range(rng.randrange(33))]
        exact = [min(65535, max(0, 256 * b.threshold + Fraction(coercion, 2)
                               * (1 - b.armed) - abs(b.sentiment) - shock))
                 for b in blocs]
        expected = _waves([b.clout for b in blocs], exact,
                          sum(b.clout for b in blocs if b.dissenting),
                          [i for i, b in enumerate(blocs)
                           if b.eligible and b.sentiment < 0 and not b.dissenting])
        for cursor in (False, True):
            assert _kuran_waves(blocs, coercion, shock, cursor=cursor) == expected


def run():
    _check_regen()
    _check_storylets()
    _check_cascades()
    _check_deadlines()
    _check_guests()
    results = []
    directory = []
    for index, (label, (old, _blocked, flat, _, _grouped, hhtw)) in enumerate(
            _deadline_results(extra=(_HHTimeWheel,))):
        if index < 3:
            results.append(dict(
                name="D33 obligation deadlines", unit="u32 reads+writes",
                fixture=f"{label}, 64 days incl build and rearm vs D33 flat sentinel scan (64-day HH-TW + uniform run)",
                baseline=old, optimized=hhtw))
        directory.append(dict(
            name="D33 deadline directory", unit="resident u32 reads+writes",
            fixture=f"{label}, 64 days vs fused flat, 64-day HH-TW + uniform run + active_count reload",
            baseline=flat, optimized=hhtw))
    results.extend(directory)

    image = Random(44005).randbytes(65536)
    for dense in (False, True):
        calls = []
        for tick in range(64):
            if dense:
                edits = [(SCRATCH, bytes(len(image) - SCRATCH))]
            else:
                edits = [(SCRATCH + 512 * ((tick + k) % 104), b'work')
                         for k in range(4)]
            calls.append((edits, True))
        # Last entry collects all outstanding cleanup costs.
        old, new = _guest_trace_reg(image, calls + [([], True)])
        label = "1 bulk store covering all 104 stripes" if dense else "4 four-byte stores on separate stripes"
        results.append(dict(
            name="D32 transient reset", unit="logical bytes read+written",
            fixture=f"64 KiB guest, {label} per call, 64 calls + drain vs full reset (reg 2xu64 dirty mask + CoW ABI)",
            baseline=old, optimized=new))
    for label, (old, new) in _abi_results_cow():
        results.append(dict(
            name="D32 ABI reset", unit="logical bytes read+written",
            fixture=f"12 KiB each, {label}, 64 calls + drain each vs full reset (reg u8 mask + CoW read-only ABI)",
            baseline=old, optimized=new))
    return results


if __name__ == '__main__':
    print(run())
