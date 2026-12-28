"""Try the two evening shifts at the Alley of Ovens. Run with python3 -ISB."""
import argparse
from dataclasses import dataclass, replace
from pathlib import Path
import sys

if __package__:
    from . import street as s
    from . import market as m
    from . import policy
else:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from bylaw import street as s
    from bylaw import market as m
    from bylaw import policy


WITNESSES = {m.U: "Mira", m.V: "Oran", m.W: "Tavi", m.Z: "Ana"}
HOLDERS = {s.TIN: "Tin", s.RO: "Ro"}
TERMS = ("one parcel", "cloth", "guide", "enclosed lamp", "before the bell", "cleaning fee")
REQUESTS = (s.Petition(101, 17, 5, 3), s.Petition(102, 19, 2, 2),
            s.Petition(103, 3, 4, 3))


@dataclass(frozen=True)
class History:
    before: s.Street
    reading: s.Reading
    after: s.Street
    first: s.Street
    later: s.Street
    training: str
    curfew: bool


def offer_help(st, destination):
    """A prompt using today's order and three public filings. No future visits."""
    if st.day != 4 or destination not in range(3):
        return False
    positive, adverse = s.docket(st)
    if adverse or len(positive) != 3 or tuple((w, x) for w, _, x in positive) != (
            (m.U, 17), (m.V, 17), (m.V, 17)):
        return False
    # Days two and three are interchangeable. The clerk needn't reveal times.
    a, b, c = (g for _, g, _ in positive)
    return b != c and (a == destination or {a, destination} == {b, c})


def trials(cover=(), keeper=s.TIN, extra=False, withheld=(), stops="IICCWW"):
    if type(stops) is not str or sorted(stops) != sorted("IICCWW"):
        raise ValueError("two visits per frontage")
    st = s.Street(seat=s.Seat(holder=keeper))
    for day in range(1, (12 if extra else 6) + 1):
        group = "ICW".index(stops[(day - 1) % 6])
        help_given = offer_help(st, group) if cover == "ask" else day in cover
        order = m.Order(group, cover=help_given, wrap=day > 6, after_bell=day > 6)
        st = s.issue(st, st.seat, order)
        st = s.deliver(st, order)
        pin = s.observe(st.visits[-1])
        st = s.file(st, pin, pin.act.sale.witness, public=True,
                    willing=day not in withheld, word=pin.fact)
    return s.register(st, REQUESTS)


def run(cover=(), keeper=s.TIN, decision="both", training="none",
        notice=True, curfew=False, extra=False, stops="IICCWW"):
    before = trials(cover, keeper, extra, stops=stops)
    reading = s.consider(before)
    draft = s.sign(before, before.seat, reading, decision)
    after = s.enact(draft, draft.pending) if draft.pending else draft
    informed = s.read(after, m.PARENT) if after.laws else after
    first = s.deliver(informed, m.Order(1))
    # The intervening district is held fixed in this counterfactual.
    next_day = s.advance(first, 21 * 365 + 1)
    next_holder = s.RO if keeper == s.TIN else s.TIN
    st = s.appoint(next_day, replace(next_day.seat, holder=next_holder, tenure=2))
    st = s.employ(st, willing=True, appointed=True)
    if training != "none":
        st = s.lesson(st, teach=True, study=True, present=True, correct=training == "pass")
    if notice and st.laws:
        st = s.read(st, m.JUN)
    later = s.deliver(st, m.Order(1, wrap=st.shop.learned), m.Shift(higher_ban=curfew))
    return History(before, reading, after, first, later, training, curfew)


def _terms(mask):
    return " or ".join(" + ".join(t for i, t in enumerate(TERMS) if x >> i & 1)
                       or "any load" for x in policy.minima(mask)) or "closed"


def _outcome(visit):
    sale = visit.sale
    if sale.route == "decline":
        return "the courier declined"
    way = "hot through the alley" if sale.route == "lane" else "cold by the toll road"
    return f"{way}. The shop received {sale.paid} coins"


def show(history):
    """An investigator's readback that includes public filings and shop books."""
    before, after = history.before, history.after
    print("THE ALLEY OF OVENS")
    print("Every dusk the baker takes a pie to someone on the late shift.")
    print("The paid road is too long to serve it hot. For now the alley needs a trial pass.")
    print()
    free = before.shop.free_evenings
    earned = before.shop.helper
    evenings = ("no evenings", "one evening", "both evenings")[free]
    wages = ("no pay", "one coin", "two coins")[earned]
    print(f"You kept {evenings} free and earned {wages} at the stall.")
    for group, location in enumerate(m.FRONTAGES):
        names = [WITNESSES[c.pin.act.sale.witness] for c in before.cases
                 if c.pin.act.order.frontage == group]
        filed = (names[0] + " signed twice" if len(names) == 2 and names[0] == names[1]
                 else " and ".join(names) + " signed")
        print(f"At the {location}, {filed}.")
    print()
    reason = policy.objection(*s.docket(before), 17, True)
    if reason:
        _, blocked, seen, required = reason
        places = " and ".join(m.FRONTAGES[x] for x in blocked)
        print(f"A lasting rule needs {required} independent witnesses for the {places}.")
        print(f"Only {seen} signed there.")
    else:
        print("Each stop can name its own witness even if one signer withdraws.")
    print(f"{HOLDERS[before.seat.holder]} hears the clinic's request and the neighbors' objections.")
    if after.laws:
        first, standing = after.laws[-1].terms
        print("For 90 days the gate allows " + _terms(first) + ".")
        print("After that the gate is " + ("open for " + _terms(standing) if standing else "closed") + ".")
    else:
        print("The keeper declined to change the rule.")
    print()
    print("The next order arrived " + _outcome(history.first.visits[-1]) + ".")
    print("Twenty-one years later Jun takes the same job under a new keeper.")
    later = history.later
    if later.shop.learned:
        print("Jun spent a shift learning to wrap a tray and brought it in cloth.")
    elif history.training == "fail":
        print("The practice wrap came loose. Jun spent a shift and a piece of cloth.")
    if later.laws and not later.notice:
        print("Jun never received the current notice.")
    if history.curfew:
        print("A new curfew closes the alley tonight.")
    print("The clinic's pie arrived " + _outcome(later.visits[-1]) + ".")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cover", choices=("none", "four", "five", "both", "ask"), default="none",
                        help="Cover the stall, or use ask to follow advice from the first three public filings.")
    parser.add_argument("--keeper", choices=("tin", "ro"), default="tin")
    parser.add_argument("--stops", default="IICCWW",
                        help="Six evenings in order. Use I for inn, C for clinic and W for weavers twice each.")
    parser.add_argument("--vote", choices=("both", "season", "refuse"), default="both",
                        help="Set the independent keeper's response.")
    parser.add_argument("--training", choices=("none", "fail", "pass"), default="none")
    parser.add_argument("--no-notice", action="store_true", help="Jun misses the posted rule.")
    parser.add_argument("--curfew", action="store_true", help="Close the gate on Jun's trip.")
    args = parser.parse_args()
    if sorted(args.stops) != sorted("IICCWW"):
        parser.error("--stops needs exactly two I, two C and two W")
    cover = {"none": (), "four": (4,), "five": (5,), "both": (4, 5), "ask": "ask"}
    history = run(cover[args.cover], s.TIN if args.keeper == "tin" else s.RO,
                  args.vote, args.training, not args.no_notice, args.curfew, stops=args.stops)
    show(history)


if __name__ == "__main__":
    main()
