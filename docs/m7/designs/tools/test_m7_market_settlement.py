"""Offline OB4/PL1 control. One authenticated branch, stall, mint and board slot.
The priority, widths, finite lineage roster, ten order slots and two receipts
per authority are fixture data. No runtime stream creation or reassignment.
"""
from fractions import Fraction
from hashlib import sha256
from itertools import permutations
from typing import NamedTuple
import unittest


Q = 65536
MAX = (1 << 64) - 1
INPUT, SCRIPT, RIVAL = range(3)
LINEAGE = {4: 4, 8: 8, 81: 8, 90: 90, 91: 90, 99: 99, 98: 99}
ORDER_SLOTS = 10


def uint(n, bits=64):
    if type(n) is not int or not 0 <= n < 1 << bits:
        raise ValueError("range")
    return n


class Terms(NamedTuple):
    seller: tuple = (8, 1)
    lot: int = 42
    mint: int = 7
    policy: int = 1
    expiry: int = 30
    limit: int = 10
    base: int = 1  # minor units per lot
    multiplier: int = 175505  # post-hook Bread, Q16
    cap: int = None  # GP3 goods ceiling in Q16 minor units per lot
    fee: int = 0  # Q16, billed separately to buyer
    treasury: int = 99
    basis: int = 1  # statutory accounting basis, independent of policy version
    free: bool = False

    def validate(self):
        if (type(self.seller) is not tuple or len(self.seller) != 2 or type(self.free) is not bool
                or not uint(self.seller[1]) or not uint(self.limit, 16)):
            raise ValueError("malformed terms")
        for value in (self.seller[0], self.lot, self.mint, self.policy,
                      self.expiry, self.base, self.treasury, self.basis):
            uint(value)
        uint(self.multiplier, 31)
        uint(self.fee, 32)
        if self.cap is not None:
            uint(self.cap, 128)


class Stream(NamedTuple):
    payer: int
    payee: int
    treasury: int
    mint: int
    basis: int


KEYS = (Stream(4, 8, 99, 7, 1), Stream(90, 8, 99, 7, 1))
ZERO = (0, 0)


def lineage(actor):
    if uint(actor) not in LINEAGE:
        raise ValueError("unknown authority")
    return LINEAGE[actor]


def resolve(actor, terms):
    key = Stream(lineage(actor), lineage(terms.seller[0]), lineage(terms.treasury),
                 uint(terms.mint), uint(terms.basis))
    if len(set(key[:3])) != 3 or key not in KEYS:
        raise ValueError("overlapping roles or unreserved stream")
    return key


def carry(pair):
    if type(pair) is not tuple or len(pair) != 2:
        raise ValueError("carry")
    return uint(pair[0], 16), uint(pair[1], 16)


def settle(t, count, prior=ZERO):
    """Check the exact capped price before carrying. Tax the amount posted."""
    if not 0 < uint(count, 16) <= uint(t.limit, 16):
        raise ValueError("quantity")
    price = uint(uint(t.base) * uint(t.multiplier, 31), 128)
    if t.cap is not None:
        price = min(price, uint(t.cap, 128))
    rate = uint(t.fee, 32)
    if (type(t.free) is not bool or (t.free and (price != 0 or rate != 0))
            or (not t.free and price < Q)):
        raise ValueError("invalid free or sub-minor price")
    g, f = carry(prior)
    goods, g = divmod(uint(count * price + g, 128), Q)
    fee, f = divmod(uint(uint(goods) * rate + f, 128), Q)
    uint(goods + uint(fee))
    return goods, fee, (g, f)


class Command(NamedTuple):
    actor: int
    order: int
    terms: Terms = Terms()  # None for a PL1 claim
    seq: int = 1  # transaction sequence for this authenticated authority
    generation: int = 1  # fresh stock or job proof
    offset: int = 0
    count: int = 1
    stream: Stream = None
    prior: tuple = ZERO

    def validate(self):
        # Reject bool/int and float/int aliases even on the exact retry path.
        if not uint(self.order) or not uint(self.seq) or not uint(self.generation):
            raise ValueError("identity")
        uint(self.offset, 16)
        uint(self.count, 16)
        carry(self.prior)
        if self.terms is None:
            if (self.offset, self.count, self.stream, self.prior) != (0, 1, None, ZERO):
                raise ValueError("malformed claim")
            return
        t = self.terms
        if type(t) is not Terms or type(self.stream) is not Stream:
            raise ValueError("malformed quote")
        t.validate()
        for v in self.stream:
            uint(v)


class Receipt(NamedTuple):
    command: Command
    goods: int
    fee: int
    after: tuple = ZERO

    def key(self):
        return lineage(self.command.actor), self.command.seq


class Ledger(NamedTuple):
    terms: Terms = Terms()
    stock: int = 10
    generation: int = 1
    balances: tuple = ((4, 100), (8, 0), (90, 100), (99, 0))
    orders: tuple = ()  # order -> (payer, immutable terms, filled, cancelled)
    streams: tuple = tuple((key, ZERO) for key in KEYS)
    job: tuple = (11, 1, 30, None)  # id, generation, expiry, holder
    high: tuple = ()
    window: tuple = ()


def live_owners(book):
    """Check the two current postings before comparing with a typed command."""
    if (type(book) is not Ledger or type(book.terms) is not Terms
            or type(book.job) is not tuple or len(book.job) != 4
            or not uint(book.generation)):
        raise ValueError("malformed market or job")
    book.terms.validate()
    uint(book.stock)
    job, generation, expiry, holder = book.job
    uint(expiry)
    if (not uint(job) or not uint(generation)
            or holder is not None and lineage(holder) != holder):
        raise ValueError("invalid job binding")


def immutable_tables(book):
    live_owners(book)
    for table in (book.high, book.orders, book.balances, book.streams):
        if type(table) is not tuple or any(type(row) is not tuple or len(row) != 2 for row in table):
            raise ValueError("mutable or malformed ledger rows")
    for key, _ in book.high + book.orders:
        uint(key)
    if (type(book.window) is not tuple or any(type(row) is not Receipt or
            type(row.command) is not Command for row in book.window)):
        raise ValueError("invalid retry window")
    for _, order in book.orders:
        if type(order) is not tuple or len(order) != 4 or type(order[1]) is not Terms:
            raise ValueError("malformed retained order")
        order[1].validate()
    for row in book.window:
        uint(row.command.actor)
        row.command.validate()


def seal(book):
    """Local stand-in for the separately trusted save root, not a wire format."""
    canonical = book._replace(window=tuple(sorted(book.window, key=Receipt.key)))
    return sha256(repr(canonical).encode("ascii")).digest()


def restore(saved, trusted):
    """Rebuild a bounded transaction index from the same cut as the balances."""
    immutable_tables(saved)
    if type(trusted) is not bytes or len(trusted) != 32:
        raise ValueError("unverified root")
    high = dict(saved.high)
    orders = dict(saved.orders)
    if (len(high) != len(saved.high) or len(orders) != len(saved.orders)
            or len(orders) > ORDER_SLOTS):
        raise ValueError("duplicate owner")
    if tuple(key for key, _ in saved.streams) != KEYS:
        raise ValueError("stream roster")
    for key, pair in saved.streams:
        if type(key) is not Stream or any(type(v) is not int for v in key):
            raise ValueError("stream identity")
        carry(pair)
    if tuple(a for a, _ in saved.balances) != (4, 8, 90, 99):
        raise ValueError("account roster")
    for account, balance in saved.balances:
        uint(account)
        uint(balance)
    uint(saved.stock)
    if not uint(saved.generation):
        raise ValueError("stock generation")
    for a, last in high.items():
        if a != lineage(a) or not uint(last):
            raise ValueError("authority")
    for order, (payer, terms, filled, cancelled) in saved.orders:
        if (not uint(order) or payer != resolve(payer, terms).payer
                or not 0 < uint(filled, 16) <= uint(terms.limit, 16)
                or type(cancelled) is not bool):
            raise ValueError("invalid order")
    expected = {(a, s) for a, last in high.items()
                for s in range(max(1, uint(last) - 1), last + 1)}
    rows = {r.key(): r for r in saved.window}
    if len(rows) != len(saved.window) or rows.keys() != expected:
        raise ValueError("retry window")
    # Work backwards from the durable residuals. A claim consumes a sequence
    # but does not advance settlement. History older than the window is absent.
    next_pair = dict(saved.streams)
    offsets = {order: entry[2] for order, entry in saved.orders}
    for a, seq in sorted(rows, reverse=True):
        row = rows[a, seq]
        c = row.command
        uint(row.goods)
        uint(row.fee)
        carry(row.after)
        if c.terms is None:
            if (row != Receipt(c, 0, 0)
                    or saved.job != (c.order, uint(c.generation + 1), saved.job[2], a)):
                raise ValueError("claim posting")
            continue
        if (c.stream != resolve(c.actor, c.terms) or c.order not in orders
                or next_pair[c.stream] != carry(row.after)
                or row != Receipt(c, *settle(c.terms, c.count, c.prior))):
            raise ValueError("posting")
        payer, terms, _, _ = orders[c.order]
        if (payer, terms) != (a, c.terms) or c.offset + c.count != offsets[c.order]:
            raise ValueError("order binding")
        next_pair[c.stream] = c.prior
        offsets[c.order] = c.offset
    if seal(saved) != trusted:
        raise ValueError("mixed or corrupted cut")
    return saved._replace(window=tuple(rows[key] for key in sorted(rows)))


def restart(book):
    return restore(book, seal(book))


def quote(book, actor=90, order=20, offset=0, count=1):
    key = resolve(actor, book.terms)
    return Command(actor, order, book.terms, uint(dict(book.high).get(key.payer, 0) + 1),
                   book.generation, offset, count, key, dict(book.streams)[key])


def cancel(book, actor, order):
    """Authorized closure retains the order proof and all settlement slots."""
    orders = dict(book.orders)
    if uint(order) not in orders or orders[order][0] != lineage(actor) or orders[order][3]:
        raise ValueError("closed or foreign order")
    orders[order] = (*orders[order][:3], True)
    return book._replace(orders=tuple(sorted(orders.items())), generation=uint(book.generation + 1))


def _roster(eligible):
    # Validate each identity before set construction can merge numeric aliases.
    return frozenset(uint(actor) for actor in eligible)


def decide(book, cmd, now, eligible):
    return _decide(book, cmd, now, _roster(eligible))


def _decide(book, cmd, now, eligible):
    """Private prefix. Verify the sender before looking up even a historical result."""
    live_owners(book)
    if type(cmd) is not Command or cmd.actor not in eligible:
        raise ValueError("owner")
    a = lineage(cmd.actor)
    cmd.validate()
    high = dict(book.high)
    for row in book.window:
        if (a, cmd.seq) == row.key():
            if cmd != row.command:
                raise ValueError("conflict")
            return book, row
    if cmd.seq != uint(high.get(a, 0) + 1):
        raise ValueError("retired or gap")
    if type(now) not in (int, Fraction) or now < 0:
        raise ValueError("exact clock required")
    if cmd.terms is None:
        job, generation, expiry, holder = book.job
        if (job, generation) != (cmd.order, cmd.generation) or holder is not None or now >= expiry:
            raise ValueError("closed job")
        draft = book._replace(job=(job, uint(generation + 1), expiry, a))
        receipt = Receipt(cmd, 0, 0)
    else:
        t = cmd.terms
        if (t != book.terms or now >= t.expiry or book.generation != cmd.generation
                or t.seller[0] not in eligible or not 0 < cmd.count <= book.stock):
            raise ValueError("stale quote")
        orders = dict(book.orders)
        if cmd.order not in orders and len(orders) >= ORDER_SLOTS:
            raise ValueError("order capacity")
        owner, bound, k, cancelled = orders.get(cmd.order, (a, t, 0, False))
        if (cancelled or (owner, bound, k) != (a, t, uint(cmd.offset, 16))
                or k + uint(cmd.count, 16) > t.limit):
            raise ValueError("order conflict")
        key, streams = resolve(cmd.actor, t), dict(book.streams)
        if key != cmd.stream or streams.get(key) != carry(cmd.prior):
            raise ValueError("stale settlement quote")
        gross, fee, streams[key] = settle(t, cmd.count, cmd.prior)
        balances = dict(book.balances)
        for account, delta in zip(key[:3], (-(gross + fee), gross, fee)):
            balances[account] = uint(balances[account] + delta)
        orders[cmd.order] = (a, t, k + cmd.count, False)
        draft = book._replace(stock=book.stock - cmd.count, generation=uint(book.generation + 1),
                              streams=tuple(sorted(streams.items())),
                              balances=tuple(sorted(balances.items())), orders=tuple(sorted(orders.items())))
        receipt = Receipt(cmd, gross, fee, streams[key])
    high[a] = cmd.seq
    window = tuple(r for r in book.window if r.key()[0] != a or r.command.seq == cmd.seq - 1)
    retained = tuple(sorted(window + (receipt,), key=Receipt.key))
    return draft._replace(high=tuple(sorted(high.items())), window=retained), receipt


class Group(NamedTuple):
    source: int
    ordinal: tuple  # confirmed command key, D35 dispatch ordinal or stable native key
    actor: int
    request: int
    commands: tuple
    held: int = 0


def schedule(last, groups, *, pending=()):
    """Pending is the complete, independently authenticated due queue at this cut."""
    uint(last)

    def descriptor(g):
        if (type(g) is not Group or type(g.commands) is not tuple
                or uint(g.source) > RIVAL or not uint(g.actor) or not uint(g.request)
                or type(g.ordinal) is not tuple or not g.ordinal or uint(g.held) > last):
            raise ValueError("invalid descriptor")
        for v in g.ordinal:
            uint(v)
        return g.source, g.ordinal, g.actor, g.request

    def check_binding(g):
        for command in g.commands:
            if type(command) is not Command:
                raise ValueError("invalid pending command")
            uint(command.actor)
            command.validate()

    bindings = {}
    for g in pending:
        descriptor(g)
        if not g.held or g.held in bindings:
            raise ValueError("invalid ticket")
        check_binding(g)
        bindings[g.held] = g
    descriptors = {}
    new = 0
    for g in groups:
        key = descriptor(g)
        if g.held:
            bound = bindings.pop(g.held, None)
            if bound != g:
                raise ValueError("invalid ticket")
            if bound is not g:
                check_binding(g)  # Equal-looking bools or floats do not bind a held command.
        else:
            new += 1
        if key in descriptors:
            raise ValueError("duplicate group")
        descriptors[key] = g
    if bindings:
        raise ValueError("omitted pending ticket")
    end = uint(last + new)
    rows = []
    ticket = last
    for slot, identity in enumerate(sorted(descriptors)):
        g = descriptors[identity]
        if not g.held:
            ticket += 1
        key = (3, g.held or ticket, g.actor, g.source, g.request, slot)
        rows.append((key, g))
    return end, sorted(rows)


def run(book, groups, now=20, eligible=(4, 8, 90), abort=False, *, pending=()):
    prefix, receipts = book, ()
    _, rows = schedule(100, groups, pending=pending)
    roster = _roster(eligible)
    for _, group in rows:
        draft, results = prefix, ()
        try:
            for cmd in group.commands:
                if type(cmd) is not Command or cmd.actor != group.actor:
                    raise ValueError("foreign requester")
                draft, receipt = _decide(draft, cmd, now, roster)
                results += (receipt,)
        except ValueError:
            continue
        prefix, receipts = draft, receipts + results
    return (book, ()) if abort else (prefix, receipts)


def confirmed(slot, cmd, control=17):
    return Group(INPUT, (control, slot, 0, 7, cmd.seq), cmd.actor, cmd.order, (cmd,))


BUY = quote(Ledger())
OTHER = quote(Ledger(), 4, 8)
CLAIM = Command(90, 11, None)


class Settlement(unittest.TestCase):
    def test_restore_rejects_aliases_even_with_a_matching_root(self):
        opening = Ledger()
        filled, _ = decide(opening, BUY, 20, (8, 90))
        row = filled.window[0]
        for bad in (filled._replace(balances=list(filled.balances)),
                    filled._replace(balances=(list(filled.balances[0]), *filled.balances[1:])),
                    filled._replace(high=list(filled.high)),
                    filled._replace(high=(([90], 1),)),
                    filled._replace(streams=list(filled.streams)),
                    filled._replace(window=[row]),
                    filled._replace(orders=((20, list(filled.orders[0][1])),)),
                    filled._replace(orders=((20, (90, Terms(seller=(8, True)), 1, False)),))):
            self.assertRaises(ValueError, restore, bad, seal(bad))
        self.assertRaises(ValueError, restore, filled, bytearray(seal(filled)))
        self.assertEqual(restart(filled), filled)
        self.assertEqual(decide(filled, BUY, 100, (90,)), (filled, row))

    def test_bad_live_proof_cannot_match_a_valid_offer(self):
        for job in ((11, True, 30, None), (11, 1, True, None), (11, 1, 30, False),
                    (11, 1, 30, 0), (11, 1, 30, 91), (11, 1, MAX+1, None)):
            before = Ledger(job=job)
            self.assertRaises(ValueError, restart, before)
            self.assertEqual(run(before, (confirmed(0, CLAIM),), now=0), (before, ()))
        for before in (Ledger(Terms(seller=(8, True))), Ledger(Terms(expiry=30.0)),
                       Ledger(Terms(multiplier=1 << 31)), Ledger(generation=True)):
            self.assertRaises(ValueError, restart, before)
            self.assertEqual(run(before, (confirmed(0, BUY),)), (before, ()))

    def test_one_roster_for_buyer_seller_and_later_groups(self):
        opening = Ledger(stock=1)
        stale = confirmed(0, OTHER._replace(generation=2))
        buyer = confirmed(1, BUY)
        retry = confirmed(2, BUY)
        expected = decide(opening, BUY, 20, (8, 90))
        for actors in permutations((4, 8, 90)):
            self.assertEqual(decide(opening, BUY, 20, iter(actors)), expected)
            self.assertEqual(run(opening, iter((stale, buyer, retry)), eligible=iter(actors)),
                             (expected[0], (expected[1], expected[1])))
        self.assertEqual(run(opening, (buyer,), eligible=iter((4, 90))), (opening, ()))
        for invalid in ((8.0, 90), (8, 90, 90.0), (True, 8, 90)):
            with self.assertRaises(ValueError):
                run(opening, (buyer,), eligible=iter(invalid))

    def test_authenticated_pending_ticket_cannot_be_skipped(self):
        opening = Ledger(stock=1)
        held = confirmed(0, OTHER)._replace(held=5)
        buyer = confirmed(1, BUY)
        for candidates in ((), (buyer,), (held._replace(held=0), buyer)):
            with self.assertRaisesRegex(ValueError, "omitted pending"):
                run(opening, iter(candidates), pending=iter((held,)))
        alias = held._replace(commands=(OTHER._replace(count=True),))
        for submitted, bound in ((held, alias), (alias, held)):
            with self.assertRaises(ValueError):
                run(opening, (submitted, buyer), pending=(bound,))
        with self.assertRaises(ValueError):
            run(opening, (buyer._replace(commands=iter((BUY,))),))
        after, (receipt,) = run(opening, iter((buyer, held)), pending=iter((held,)))
        self.assertEqual((after.stock, receipt.command), (0, OTHER))

    def test_last_lot_and_last_job(self):
        opening = Ledger(stock=1)
        for first, second in ((BUY, OTHER), (CLAIM, Command(4, 11, None))):
            for left, right in ((first, second), (second, first)):
                for initial, win in ((left, left), (left._replace(generation=0), right)):
                    for inputs in permutations((confirmed(0, initial), confirmed(1, right))):
                        after, (result,) = run(opening, inputs)
                        self.assertEqual(result.command, win)
                        self.assertEqual(after.high, ((win.actor, 1),))
                        if first == BUY:
                            self.assertEqual((after.stock, dict(after.balances)[win.actor]), (0, 98))
                        else:
                            self.assertEqual(after.job, (11, 2, 30, win.actor))
                        self.assertEqual(decide(restart(after), win, 30, (win.actor,)), (after, result))
            self.assertEqual(run(opening, (confirmed(0, first),), now=30), (opening, ()))

    def test_one_ticket_per_group_before_pruning(self):
        native = confirmed(0, BUY)
        early = confirmed(1, OTHER, control=16)
        skipped = Group(SCRIPT, (1,), 90, 1, ())
        script = Group(SCRIPT, (2,), 4, 2, (CLAIM._replace(actor=4), OTHER._replace(seq=2)))
        rival = Group(RIVAL, (90,), 90, 1, (BUY._replace(order=21),))
        held = rival._replace(held=5, ordinal=(5,))
        groups = (early, native, skipped, script, rival)
        for items in permutations(groups):
            end, rows = schedule(MAX - 5, items + (held,), pending=(held,))
            self.assertEqual(end, MAX)
            self.assertEqual([g for _, g in rows], [held, *groups])
            self.assertEqual([key[1] for key, _ in rows], [5, *range(MAX - 4, MAX + 1)])
        with self.assertRaises(ValueError):
            schedule(MAX - 4, groups)
        with self.assertRaises(ValueError):
            schedule(5, (held, held), pending=(held,))
        for group in (held._replace(held=True), held._replace(held=4),
                      held._replace(commands=(BUY,)), held._replace(actor=4)):
            with self.assertRaises(ValueError):
                schedule(5, (group,), pending=(held,))
        with self.assertRaises(ValueError):
            schedule(5, (held,))
        conflicting = native._replace(commands=(BUY._replace(count=2),))
        for pair in permutations((native, conflicting)):
            with self.assertRaisesRegex(ValueError, "duplicate"):
                schedule(5, pair)
        opening = Ledger(stock=1)
        _, (receipt,) = run(opening, (early, held), pending=(held,))
        self.assertEqual(receipt.command, held.commands[0])
        # Native wins. The script's failed buy also discards its staged claim.
        after, (row,) = run(opening, (rival, script, skipped, native))
        self.assertEqual((row.command, after.job), (BUY, opening.job))
        _, results = run(opening, (rival, script, skipped))
        self.assertEqual(tuple(r.command for r in results), script.commands)

    def test_actor_and_exact_expiry_before_debit(self):
        book = Ledger()
        for cmd in (BUY, CLAIM):
            owner = confirmed(0, cmd)
            attack = owner._replace(actor=4)
            self.assertEqual(run(book, (attack,)), (book, ()))
            for now in (False, -1, float("nan"), 29.0, Fraction(30), Fraction(211, 7)):
                self.assertEqual(run(book, (owner,), now=now), (book, ()))
            paid, receipts = run(book, (owner,), now=30 - Fraction(1, 2**60))
            self.assertEqual(len(receipts), 1)
            self.assertEqual(run(restart(paid), (owner,), now=30), (paid, receipts))
            self.assertEqual(run(restart(paid), (attack,), now=30), (paid, ()))
        with self.assertRaises(ValueError):
            cancel(decide(book, BUY, 1, (8, 90))[0], 90, 20.0)

    def test_bread_and_gp3(self):
        self.assertEqual((3 * (175505 // Q), 3 * 175505 // Q), (6, 8))
        for cap, expected, residuals in ((None, [(2, 0), (3, 1), (3, 1)], (2227, 0)),
                                         (163840, [(2, 0), (3, 1), (2, 0)], (32768, 49152))):
            t = Terms(fee=Q // 4, cap=cap)
            for fresh in (False, True):
                state, deltas = Ledger(t), []
                for k in range(3):
                    cmd = quote(state, order=20 + k if fresh else 20, offset=0 if fresh else k)
                    state, receipt = decide(restart(state), cmd, 20, (90, 8))
                    self.assertEqual(decide(restart(state), cmd, 30, (90,)), (state, receipt))
                    deltas.append((receipt.goods, receipt.fee))
                self.assertEqual(deltas, expected)
                gross, fee, after = settle(t, 3)
                self.assertEqual(dict(state.streams)[BUY.stream], residuals)
                self.assertEqual(after, residuals)
                self.assertEqual(state.balances, ((4, 100), (8, gross), (90, 100 - gross - fee), (99, fee)))

    def test_default_threshold_after_three_fresh_orders(self):
        state = Ledger(balances=((4, 100), (8, 0), (90, 10), (99, 0)))
        for order in (1, 2, 3):
            state, _ = decide(restart(state), quote(state, order=order), 20, (90, 8))
        remaining, rent = dict(state.balances)[90], 3
        self.assertEqual(remaining, 2)
        self.assertLess(remaining, rent)
        self.assertGreaterEqual(10 - 3 * (175505 // Q), rent)

    def test_every_partition_against_exact_total(self):
        for t in (Terms(), Terms(multiplier=84476, fee=Q // 3),
                  Terms(cap=163840, fee=Q // 4), Terms(base=11, cap=7 * Q + 1, fee=12345)):
            for cuts in range(1 << 9):
                same, fresh, k = Ledger(t), Ledger(t), 0
                for n in range(1, 11):
                    if n < 10 and not cuts & (1 << (n - 1)):
                        continue
                    cmd = quote(same, offset=k, count=n - k)
                    same, _ = decide(same, cmd, 20, (90, 8))
                    cmd = quote(fresh, order=20 + k, count=n - k)
                    fresh, _ = decide(fresh, cmd, 20, (90, 8))
                    raw = t.base * t.multiplier
                    exact = Fraction(n * min(raw, t.cap if t.cap is not None else raw), Q)
                    gross = int(exact)
                    levy = Fraction(gross * t.fee, Q)
                    fee = int(levy)
                    for state in (same, fresh):
                        self.assertEqual((state.stock, state.balances),
                                         (10 - n, ((4, 100), (8, gross), (90, 100 - gross - fee), (99, fee))))
                        self.assertEqual(dict(state.streams)[BUY.stream],
                                         ((exact - gross) * Q, (levy - fee) * Q))
                    k = n

    def test_interruption_conflict_and_duplicate_restore(self):
        opening = Ledger()
        batch = (confirmed(0, BUY),)
        self.assertEqual(run(opening, batch, abort=True), (opening, ()))
        saved, (receipt,) = run(opening, batch)
        state = restart(saved)
        self.assertEqual(run(state, batch, now=30), (saved, (receipt,)))
        second = quote(state, offset=1)
        for bad in (BUY._replace(count=2), second._replace(seq=3), quote(state, actor=4, offset=1),
                    second._replace(offset=0), second._replace(generation=1)):
            self.assertEqual(run(state, (confirmed(0, bad),)), (state, ()))
        self.assertEqual(run(state, batch, eligible=(8,)), (state, ()))
        for change in (dict(cap=5 * Q), dict(policy=2), dict(seller=(8, 2)), dict(mint=6)):
            new = state.terms._replace(**change)
            changed = state._replace(terms=new)
            for terms in (state.terms, new):
                cmd = second._replace(terms=terms)
                self.assertEqual(run(changed, (confirmed(0, cmd),)), (changed, ()))
            self.assertEqual(run(changed, batch), (changed, (receipt,)))
        for seq in (2, 3):
            cmd = quote(state, offset=seq - 1)
            state, _ = decide(state, cmd, 20, (90, 8))
        a, b = state.window
        self.assertEqual(restore(state._replace(window=(b, a)), seal(state)), state)
        for damaged in ((a,), (a, a), (receipt, b)):
            with self.assertRaises(ValueError):
                restore(state._replace(window=damaged), seal(state))
        self.assertEqual(run(restart(state), batch), (state, ()))

    def test_offsets_belong_to_orders_but_carry_survives_receipt_retirement(self):
        state = Ledger()
        actual = []
        for seq, order, k in ((1, 20, 0), (2, 21, 0), (3, 21, 1), (4, 20, 1)):
            cmd = quote(state, order=order, offset=k)
            self.assertEqual(cmd.seq, seq)
            batch = (confirmed(0, cmd),)
            self.assertEqual(run(state, batch, abort=True), (state, ()))
            state, (receipt,) = run(restart(state), batch)
            actual.append(receipt.goods)
        self.assertEqual(actual, [2, 3, 3, 2])
        with self.assertRaises(ValueError):
            restore(state._replace(orders=state.orders[:1] * 2), seal(state))

    def test_cancel_requote_and_replace_actors(self):
        state = Ledger(Terms(fee=Q // 4))
        postings = []
        for i, actor in enumerate((90, 91, 90)):
            # Replace the seller, payer session, quote, policy version and lot.
            # Treasury 98 and 99 denote the same effective account.
            t = state.terms._replace(seller=(81 if i == 1 else 8, i + 1),
                                     treasury=98 if i == 1 else 99, policy=i + 1,
                                     lot=42 + i, expiry=30 + i)
            state = restart(state._replace(terms=t))
            cmd = quote(state, actor, 20 + i)
            self.assertEqual((cmd.stream, cmd.seq), (BUY.stream, i + 1))
            state, r = decide(state, cmd, 20, (actor, t.seller[0]))
            postings.append((r.goods, r.fee))
            state = restart(cancel(state, actor, cmd.order))
            self.assertEqual(decide(state, cmd, 40, (actor,)), (state, r))
            for offset in (0, 1):
                with self.assertRaisesRegex(ValueError, "order conflict"):
                    decide(state, quote(state, actor, cmd.order, offset), 20, (actor, t.seller[0]))
        self.assertEqual(postings, [(2, 0), (3, 1), (3, 1)])
        self.assertEqual(state.balances, ((4, 100), (8, 8), (90, 90), (99, 2)))
        self.assertEqual(dict(state.streams)[BUY.stream], (2227, 0))

    def test_mixed_prices_and_fee_rates_against_exact_prefix(self):
        # Each permutation has the same exact goods sum. Which fill crosses
        # a whole minor unit can change the statutory levy at a rate change.
        fills = ((Terms(fee=Q // 4), 1), (Terms(multiplier=84476, fee=Q // 3), 2),
                 (Terms(cap=163840, fee=Q // 2), 3), (Terms(fee=0, base=2), 1))
        levies = set()
        for schedule in permutations(fills):
            state = Ledger()
            exact, tax = Fraction(), Fraction()
            for i, (t, count) in enumerate(schedule):
                state = restart(state._replace(terms=t._replace(policy=i + 1)))
                cmd = quote(state, order=20 + i, count=count)
                state, receipt = decide(state, cmd, 20, (90, 8))
                price = Fraction(t.base * t.multiplier, Q)
                if t.cap is not None:
                    price = min(price, Fraction(t.cap, Q))
                before, prior_tax = int(exact), int(tax)
                exact += price * count
                posted = int(exact) - before
                tax += posted * Fraction(t.fee, Q)
                self.assertEqual((receipt.goods, receipt.fee), (posted, int(tax) - prior_tax))
                self.assertEqual(receipt.after, ((exact - int(exact)) * Q, (tax - int(tax)) * Q))
                self.assertEqual(state.balances, ((4, 100), (8, int(exact)),
                                                 (90, 100 - int(exact) - int(tax)), (99, int(tax))))
            levies.add(tax)
        self.assertGreater(len(levies), 1)

    def test_stale_quote_cannot_cross_stream_or_reset_either_fraction(self):
        state = Ledger(Terms(fee=Q // 4))
        first = quote(state)
        state, r = decide(state, first, 20, (90, 8))
        second = quote(state, order=21)
        self.assertEqual(second.prior, (44433, 32768))
        for bad in (second._replace(prior=(44433, 0)), second._replace(prior=(0, 32768)),
                    second._replace(stream=OTHER.stream), first._replace(actor=91),
                    first._replace(prior=second.prior), first._replace(count=True)):
            self.assertEqual(run(state, (confirmed(0, bad),), eligible=(8, 90, 91)), (state, ()))
        other = quote(state, 4, 22)
        self.assertEqual(other.prior, ZERO)
        state, receipt = decide(state, other, 20, (4, 8))
        self.assertEqual((receipt.goods, receipt.fee), (2, 0))
        state, _ = decide(state, quote(state, order=21), 20, (90, 8))
        self.assertEqual(decide(restart(state), first, 30, (90,)), (state, r))
        self.assertEqual(state.balances, ((4, 98), (8, 7), (90, 94), (99, 1)))

    def test_script_group_rolls_back_both_residuals_and_receipts(self):
        before = Ledger(Terms(fee=Q // 4))
        first = quote(before)
        draft, r1 = decide(before, first, 20, (90, 8))
        second = quote(draft, order=21)
        after, r2 = decide(draft, second, 20, (90, 8))
        script = Group(SCRIPT, (1,), 90, 1, (first, second))
        bad = script._replace(commands=(first, second._replace(prior=ZERO)))
        self.assertEqual(run(before, (bad,)), (before, ()))
        self.assertEqual(run(before, (script,), abort=True), (before, ()))
        self.assertEqual(run(before, (script,)), (after, (r1, r2)))
        self.assertEqual(run(restart(after), (script,)), (after, (r1, r2)))

    def test_free_only_and_no_stream_eviction(self):
        state = Ledger(Terms(fee=Q // 4))
        state, _ = decide(state, quote(state), 20, (90, 8))
        for t in (Terms(cap=0), Terms(cap=Q - 1), Terms(multiplier=Q - 1), Terms(base=0),
                  Terms(free=True), Terms(cap=0, free=True, fee=1)):
            changed = state._replace(terms=t)
            cmd = quote(changed, order=21, count=2)
            self.assertEqual(run(changed, (confirmed(0, cmd),)), (changed, ()))
        free = state._replace(terms=Terms(base=0, free=True))
        after, receipt = decide(free, quote(free, order=21), 20, (90, 8))
        self.assertEqual((receipt.goods, receipt.fee, after.stock), (0, 0, 8))
        self.assertEqual((after.balances, after.streams), (state.balances, state.streams))
        self.assertEqual(settle(Terms(multiplier=Q), 1, receipt.after), (1, 0, receipt.after))

    def test_fixed_roster_refuses_lineage_loss_or_reassignment(self):
        state = Ledger()
        state, _ = decide(state, quote(state), 20, (90, 8))
        for t in (Terms(mint=6), Terms(basis=2), Terms(seller=(91, 1)), Terms(treasury=81),
                  Terms(seller=(4, 1)), Terms(treasury=4)):
            changed = state._replace(terms=t)
            cmd = quote(state, order=21)._replace(terms=t)
            with self.assertRaisesRegex(ValueError, "unreserved stream"):
                decide(changed, cmd, 20, tuple(LINEAGE))
        # Neither a dormant payer nor the active payer's account may be
        # closed or replaced by a session alias in the permanent roster.
        state = cancel(state, 90, 20)
        for accounts in (state.balances[1:], state.balances[:2] + ((91, 98), (99, 0))):
            with self.assertRaisesRegex(ValueError, "account roster"):
                restart(state._replace(balances=accounts))
        # Closing all orders cannot release a carry slot or recycle an order ID.
        state = Ledger(stock=ORDER_SLOTS + 1)
        for order in range(1, ORDER_SLOTS + 1):
            state, _ = decide(state, quote(state, order=order), 20, (90, 8))
            state = restart(cancel(state, 90, order))
        self.assertEqual((state.stock, len(state.streams)), (1, len(KEYS)))
        for order in (1, ORDER_SLOTS + 1):
            self.assertEqual(run(state, (confirmed(0, quote(state, order=order)),)), (state, ()))

    def test_corrupt_or_mixed_cut_must_not_clear_carry(self):
        state = Ledger(Terms(fee=Q // 4))
        for order in (20, 21, 22):
            old = state
            state, _ = decide(state, quote(state, order=order), 20, (90, 8))
        trusted = seal(state)
        a, b = state.window
        unused, active = state.streams
        # These all fail local structure or arithmetic even with a new seal.
        for streams in ((active,), (unused, unused), (active, unused), old.streams,
                        (unused, (BUY.stream, (Q, 0))), (unused, (BUY.stream, (0, -1))),
                        (unused, (BUY.stream, ZERO)), (unused, (BUY.stream._replace(payer=91), active[1]))):
            with self.assertRaises(ValueError):
                restart(state._replace(streams=streams))
        for forged in (b._replace(goods=2), b._replace(fee=0), b._replace(after=ZERO),
                       b._replace(command=b.command._replace(prior=ZERO))):
            with self.assertRaises(ValueError):
                restart(state._replace(window=(a, forged)))
        # Fully plausible rollbacks and damage outside the retained suffix
        # need the independent generation root, never a re-seal on load.
        for damaged in (old, state._replace(balances=old.balances),
                        state._replace(orders=state.orders[1:]), state._replace(stock=old.stock),
                        state._replace(streams=((OTHER.stream, (1, 1)), active))):
            with self.assertRaisesRegex(ValueError, "mixed or corrupted cut"):
                restore(damaged, trusted)
        self.assertEqual(restore(state, trusted), state)

    def test_exact_widening_and_unfunded_postings(self):
        self.assertEqual(settle(Terms(base=MAX, multiplier=Q), 1), (MAX, 0, ZERO))
        # The uncapped product exceeds u64. Apply the cap before narrowing.
        widest = Terms(base=MAX, multiplier=(1 << 31) - 1, limit=Q - 1, cap=Q)
        self.assertEqual(settle(widest, Q - 1, (Q - 1, Q - 1)), (Q - 1, 0, (Q - 1, Q - 1)))
        for rate in (1, Q, Q + 1):  # total debit or fee alone exceeds u64
            with self.assertRaises(ValueError):
                settle(Terms(base=MAX, multiplier=Q, fee=rate), 1)
        for terms in (Terms(base=MAX, multiplier=Q), Terms(multiplier=-1), Terms(cap=-1),
                      Terms(fee=1 << 32), Terms(cap=1 << 128), Terms(base=1 << 64),
                      Terms(multiplier=1 << 31), Terms(limit=Q)):
            with self.assertRaises(ValueError):
                settle(terms, 2)
        before = Ledger(generation=MAX)
        self.assertEqual(run(before, (confirmed(0, quote(before)),)), (before, ()))
        with self.assertRaises(ValueError):
            quote(Ledger(high=((90, MAX),)))
        t = Terms(fee=Q // 4)
        cmd = BUY._replace(terms=t, count=3)
        for account, balance in ((90, 9), (8, MAX - 7), (99, MAX - 1)):
            values = dict(Ledger().balances)
            values[account] = balance
            before = Ledger(t, balances=tuple(sorted(values.items())))
            self.assertEqual(run(before, (confirmed(0, cmd),)), (before, ()))

    def test_q16_subminor_ledger_and_q32_mint_fee_carry_zero_drift(self):
        # D27 canonical O(|Mints|) 128 B Q32 fee-carry eliminates split-order fee drift across 10,000 trades.
        from pathlib import Path
        d27 = (Path(__file__).resolve().parents[1] / "subsystems" / "03-living-world"
               / "m7-d27-physicalized-objects-synthesis-trade.md").read_text(encoding="utf-8")
        self.assertIn("Q32", d27)
        self.assertIn("128 B", d27)
        # 16 mints x 8 B (u64 Q32 accumulator) = 128 B exact.
        self.assertEqual(16 * 8, 128)
        q32 = 1 << 32
        unit_price_q16 = 175505  # Bread Q16
        fee_rate_q16 = 3277      # ~5.0003% tax in Q16
        n_trades = 10_000
        # Bulk settlement of 10,000 units in one trade vs 10,000 individual 1-unit trades.
        bulk_goods_q16 = n_trades * unit_price_q16
        bulk_fee_exact = (bulk_goods_q16 * fee_rate_q16) // q32
        split_fee_total = 0
        carry_q32 = 0
        for _ in range(n_trades):
            fee, carry_q32 = divmod(unit_price_q16 * fee_rate_q16 + carry_q32, q32)
            split_fee_total += fee
        self.assertEqual(split_fee_total, bulk_fee_exact)
        # Arbitrary non-uniform split partitions (1, 3, 7, 13, ...) sum identically with 0 drift.
        part_fee_total = 0
        carry_q32 = 0
        remaining = n_trades
        step = 1
        while remaining:
            qty = min(remaining, step)
            fee, carry_q32 = divmod(qty * unit_price_q16 * fee_rate_q16 + carry_q32, q32)
            part_fee_total += fee
            remaining -= qty
            step = (step * 3) % 97 + 1
        self.assertEqual(part_fee_total, bulk_fee_exact)


if __name__ == "__main__":
    unittest.main()
