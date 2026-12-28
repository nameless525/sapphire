"""Two minutes by the kettle. An independent LC11/12 Valley opening.

Absolute second zero is 07:00. Only Lise's recurring quay watch runs for
the first 3,598 dates. Winter adds the ridge bench, Yuni's sketch break
and one stall. The calendar, evidence and decisions are offline fixtures.
"""
from dataclasses import asdict, dataclass, fields, replace
import json

from . import society
from .fixtures import flag, integer, trade

if "." in __package__:
    from .. import watch
else:
    import watch


DAY = 86_400
PREFIX = 3_598
MORNING, BENCH, MARKET = 2_400, 14_400, 18_000  # 07:40, 11:00, noon


def at(day, offset):
    """Winter dates 1..9, offset in seconds since 07:00."""
    return (PREFIX + integer("date", day, 1, 9) - 1) * DAY + integer("second", offset, 0, DAY - 1)


END = at(9, MARKET)


@dataclass(frozen=True)
class Trial:
    run: int = 1
    branch: int = 1
    seconds: int = 3842        # actual dwell, independent of Lise's decisions
    errand: str = "nets"       # private to Kit
    mist: bool = False         # one blind second at the quay
    shutter: bool = False      # one blind second at the sketch table
    freight_due: bool = False  # a prior day-seven commitment protects the slot
    fuel: int = 1
    teach: bool = True         # Lise's choice
    study: bool = True         # Nell's reply, specific to this lesson
    fit: bool = True           # result on the actual jig
    offer: bool = True         # Nell volunteers separately for relief
    cleared: bool = True       # still authorized on the shift
    elsewhere: bool = False    # Nell misses both venues, independently confirmed
    returns: bool = True       # Kit actually stops by during late service
    buy: bool = True           # Yuni chooses the solo project
    player_order: bool = True  # a separate request for the same lot
    speak: bool = True         # Lise will offer tea privately

    def __post_init__(self):
        integer("run", self.run, 1, 2**64 - 1)
        integer("branch", self.branch, 1, 2**32 - 1)
        integer("seconds", self.seconds, 3841, 3842)
        integer("fuel", self.fuel, 0, 1)
        if type(self.errand) is not str or self.errand not in ("nets", "letters"):
            raise ValueError("Kit's errand")
        for field in fields(self):
            if field.type is bool:
                flag(field.name, getattr(self, field.name))

    @property
    def tide(self):
        return watch.Rule(DAY, MORNING, 89_401, self.seconds, 13_200, 120)

    def quay(self, opening, width):
        """Clip Kit's actual visits to a watch, including any earlier arrival."""
        rule = self.tide
        integer("watch width", width, 1, rule.q)
        integer("opening", opening, 0, watch.U64 - width)
        before = (rule.b - opening) % rule.q - rule.q
        return tuple((max(0, a), min(width, a + rule.h))
                     for a in (before, before + rule.q) if a < width and a + rule.h > 0)

    def read(self, index):
        integer("watch index", index, 0, (watch.U64 - MORNING) // DAY)
        gap = self.mist and index == PREFIX + 4
        return watch.close(MORNING, 120, self.quay(index * DAY, MORNING),
                           ((0, MORNING - int(gap)),), confirmed=True)


@dataclass(frozen=True)
class Cut:
    """Trusted, private owner state. Only view and aside narrow to a reader."""
    case: Trial
    guild: society.Society
    stall: trade.Ledger
    through: int = 0
    kettle: str = watch.EMPTY
    sketch: str = watch.EMPTY
    lise: int = 0              # winter date of her cue, or zero
    yuni: int = 0
    booking: str = ""          # holds the bench or the relief shift and fuel
    served: int = 0
    missed_shift: int = 0      # owner-confirmed failure on a live appointment
    together: bool = False
    slots: tuple = ()

    @property
    def fuel(self):
        return self.case.fuel - bool(self.served)

    @property
    def free_fuel(self):
        return self.fuel - (self.booking == "relief")

    def view(self, reader):
        """The board and one's own memory. No negative knowledge about a peer."""
        if type(reader) is not str or reader not in ("Lise", "Kit", "Yuni", "Nell", "Player"):
            raise ValueError("reader")
        board = self.guild.summary()
        result = dict(booking=self.booking, slots=list(self.slots), crew=board["crew"], as_of=board["day"],
                      qualified=board["qualifications"], tea=self.served, stock=self.stall.stock)
        if reader == "Lise":
            result.update(fuel=self.fuel, free_fuel=self.free_fuel)
            if self.lise:
                result["memory"] = dict(day=self.lise, line="Two mornings without our two minutes at the kettle.")
        if reader == "Yuni" and self.yuni:
            result["memory"] = dict(day=self.yuni, line="I haven't sketched with Nell for two mornings.")
        if reader == "Nell" and self.missed_shift:
            result["missed_shift"] = self.missed_shift
        if reader in ("Yuni", "Player"):
            actor = 90 if reader == "Yuni" else 4
            result.update(coins=dict(self.stall.balances)[actor],
                          ochre=any(row.command.actor == actor for row in self.stall.window))
        if reader == "Kit":
            result["errand"] = self.case.errand
        return result

    def aside(self, audience, *, support, willing):
        """A fresh offer only at this encounter. No acceptance or purchase."""
        flag("support", support)
        flag("willing", willing)
        if (self.served and self.through == at(self.served, BENCH) and self.together
                and self.case.speak and support and willing and type(audience) is tuple
                and len(audience) == 1 and type(audience[0]) is str and audience[0] == "Kit"):
            return "I missed our two minutes by the kettle. Want the last cup?"
        return ""

    def save(self):
        """Private replay comparison, including owner cuts and pending holds."""
        return json.dumps(asdict(self), sort_keys=True, separators=(",", ":")).encode("ascii")


def start(case=Trial()):
    if type(case) is not Trial:
        raise ValueError("opening")
    guild = society.Society(7, run=case.run, branch=case.branch)
    # The player has two coins. Yuni earns hers only upon installation.
    stall = trade.Ledger(terms=trade.Terms(base=2, multiplier=trade.Q, lot=53, expiry=8),
                         stock=1, balances=((4, 2), (8, 0), (90, 0), (99, 0)))
    return Cut(case, guild, stall)


def revise(cut, **choices):
    """Supply a later decision without editing already committed evidence.

    The lesson closes for booking at 07:40 on day six. Relief needs a fresh
    reply on day seven, then a separate clearance before the 09:00 handover.
    Either buyer can change their mind before the noon order cut.
    """
    deadlines = dict(teach=at(6, MORNING), study=at(6, MORNING), offer=at(7, MORNING),
                     cleared=at(7, 7200), buy=at(7, MARKET), player_order=at(7, MARKET))
    if (type(cut) is not Cut or not choices
            or any(k not in deadlines or cut.through >= deadlines[k] for k in choices)):
        raise ValueError("closed or foreign decision")
    return replace(cut, case=replace(cut.case, **choices))


def _watch(cut, first, count, reference):
    if not reference:
        return cut.case.tide.guarded(first * DAY, count, lambda i: cut.case.read(first + i),
                                     cut.kettle)
    signs = cut.kettle
    for i in range(count):
        signs = signs[1:] + cut.case.read(first + i)
        if signs[3:] == "+--" and signs[:4].count("+") >= 3:
            return watch.Stop(i + 1, signs, True)
    return watch.Stop(count, signs, False)


def _morning(cut, day, reference):
    case = cut.case
    step = _watch(cut, PREFIX + day - 1, 1, reference)
    booking = ""
    if (step.wake and case.teach and case.study and cut.free_fuel and not case.freight_due
            and cut.guild.opened_on and not cut.guild.trained_on[0]):
        booking = "lesson"
    elif cut.guild.trained_on[0] == day - 1 and cut.lise and case.offer and cut.free_fuel:
        booking = "relief"
    return replace(cut, kettle=step.history, lise=day if step.wake else cut.lise, booking=booking)


def _bench(cut, day, reference):
    # Resolve the booked time before observing anyone at a different venue.
    case = cut.case
    action = society.Day(day, day <= 2)
    missed_shift = cut.missed_shift
    elsewhere = day == 7 and case.elsewhere
    if cut.booking == "lesson":
        action = replace(action, teach=1, study=1, demonstration=int(not case.fit))
    elif cut.booking == "relief" and case.cleared:
        # Only the bench owner can confirm a missed appointment. Lise
        # stays on duty until handed over, even if relief was booked.
        if elsewhere:
            missed_shift = day
        else:
            action = replace(action, available=6, willing=6, vacancy=1, cover=1)
    guild, offer = society.step(cut.guild, action, reference=reference)
    slots = cut.slots + ((day + 1,) if offer.extra_capacity else ())
    if case.freight_due and day == 6 and 7 not in slots:
        raise ValueError("displaced accepted freight")
    served, together = cut.served, cut.together
    if guild.covering:
        if not cut.fuel or cut.booking != "relief":
            raise ValueError("unfunded shift")
        served = day
        # Opening late consumes the charcoal whatever Kit does.
        visits = case.quay(at(day, 7200), 7200) if case.returns else ()
        together = watch.close(7200, 120, visits, ((0, 7200),), confirmed=True) == "+"

    stall = cut.stall
    if guild.opened_on == day:
        balances = dict(stall.balances)
        balances[90] += guild.wages[2]
        stall = stall._replace(balances=tuple(sorted(balances.items())))

    # Yuni's own 09:30–10:00 sight, never a read of Lise's cue or Kit's plans.
    away = guild.lessons > cut.guild.lessons or guild.covering or elsewhere
    clear = () if guild.opened_on == day else ((0, 1800 - int(day == 6 and case.shutter)),)
    sign = watch.close(1800, 120, () if away else ((0, 1800),), clear, confirmed=True)
    sketch = cut.sketch[1:] + sign
    return replace(cut, guild=guild, stall=stall, slots=slots, served=served,
                   missed_shift=missed_shift, together=together,
                   sketch=sketch, yuni=day if watch.notice(sketch) else cut.yuni, booking="")


def _market(cut, day):
    if day != 7:
        return cut
    # Yuni can shop before noon. The player then requests any remaining lot.
    ledger = cut.stall
    for actor in (90, 4):
        if actor == 90 and (cut.yuni != day or not cut.case.buy):
            continue
        if actor == 4 and not cut.case.player_order:
            continue
        if ledger.stock and dict(ledger.balances)[actor] >= 2:
            cmd = trade.quote(ledger, actor=actor)
            ledger, _ = trade.decide(ledger, cmd, day, (actor, 8))
    return replace(cut, stall=ledger)


def advance(cut, through, *, confirmed, reference=False):
    """Advance only closed owner cuts. Each preceding result constrains the next."""
    if type(cut) is not Cut:
        raise ValueError("opening cut")
    flag("reference", reference)
    integer("confirmed through", confirmed, cut.through, END)
    integer("requested through", through, cut.through, confirmed)

    def closed(t):
        return min(PREFIX, max(0, 1 + (t - MORNING) // DAY))

    first = closed(cut.through)
    count = closed(through) - first
    if count:
        step = _watch(cut, first, count, reference)
        if step.wake:
            raise ValueError("unexpected cue before the winter opening")
        cut = replace(cut, kettle=step.history)
    for day in range(1, 10):
        if cut.through < at(day, MORNING) <= through:
            cut = _morning(cut, day, reference)
        if cut.through < at(day, BENCH) <= through:
            cut = _bench(cut, day, reference)
        if cut.through < at(day, MARKET) <= through:
            cut = _market(cut, day)
    return replace(cut, through=through)


def restore(data, case, through):
    """Replay against a separately trusted opening and committed frontier."""
    if type(data) is not bytes:
        raise ValueError("private cut")
    rebuilt = advance(start(case), through, confirmed=through)
    if rebuilt.save() != data:
        raise ValueError("unmatched private cut")
    return rebuilt


def studio():
    """Detached designer comparisons. Never expose this aggregate as a view."""
    examples = (("Ordinary", {}), ("One second less", dict(seconds=3841)),
                ("Mist at the quay", dict(mist=True)), ("Freight promised", dict(freight_due=True)),
                ("Lesson declined", dict(study=False)), ("Failed fitting", dict(fit=False)),
                ("Shift withdrawn", dict(cleared=False)), ("Missed shift", dict(elsewhere=True)),
                ("Quiet kettle", dict(returns=False)), ("Shutter closed", dict(shutter=True)),
                ("Keep the wages", dict(buy=False)))
    rows = []
    for label, changes in examples:
        opening = start(Trial(**changes))
        end = advance(opening, END, confirmed=END)
        if end != advance(opening, END, confirmed=END, reference=True):
            raise ValueError("regulars replay")
        rows.append(dict(label=label, lise=end.lise, yuni=end.yuni, lesson=end.guild.lessons,
                         qualified=bool(end.guild.trained_on[0]), fuel=end.fuel,
                         slots=list(end.slots), served=end.served, together=end.together,
                         missed_shift=end.missed_shift, player=end.view("Player"),
                         coins=end.view("Yuni")["coins"]))
    return rows
