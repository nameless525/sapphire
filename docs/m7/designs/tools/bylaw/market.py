"""Evening market in a closed, fictional Valley district.

All humans are fixture residents. Day 1 is Jun's seventh birthday. The
calendar has 365 days per year. The shop is an enterprise, not a family
bank account. The payer represents the three frontages' combined credit.
"""
from dataclasses import dataclass, fields, replace

from .policy import integer


PARENT, JUN = 10, 11
U, V, W, Z = 31, 32, 33, 34
FRONTAGES = ("inn", "clinic", "weavers")
# Witnesses at or after minute 30 are on a different shift. The roster
# belongs to the street. There is no command assigning a witness to a trip.
ROTA = ((U, U), (V, V), (V, V), (W, U), (U, W), (Z, Z))
SINGLE, CLOTH, GUIDE, LAMP, EARLY, FEE = (1, 2, 4, 8, 16, 32)
BELL = 60
WARM_FOR = 12
LAST = 2**32 - 1


def flags(obj):
    if any(f.type is bool and type(getattr(obj, f.name)) is not bool for f in fields(obj)):
        raise ValueError("boolean required")


@dataclass(frozen=True)
class Order:
    """An offered job, including terms the customer insists on."""
    frontage: int
    parcels: int = 1
    wrap: bool = False
    escort: bool = False
    lantern: bool = False
    cleanup: bool = False
    after_bell: bool = False
    cover: bool = False

    def __post_init__(self):
        integer(self.frontage, 0, 2)
        integer(self.parcels, 1, 2)
        flags(self)


@dataclass(frozen=True)
class Shift:
    """Current owner checks at the admission frontier.

    Long road access is independent of the municipal shortcut. The carrier
    can prefer the road or turn down the job. The helper and guide each
    make their own decision. They never witness an order they handle.
    """
    lane_clear: bool = True
    road_clear: bool = True
    higher_ban: bool = False
    gate_staff: bool = True
    guide_accepts: bool = True
    helper_accepts: bool = True
    carrier_accepts: bool = True
    present: bool = True
    prefers_road: bool = False
    alternative: int = 0
    watched: bool = True
    identified: bool = True
    direct: bool = True
    damaged_step: bool = False

    def __post_init__(self):
        flags(self)
        integer(self.alternative, 0, 255)


@dataclass(frozen=True)
class Shop:
    carrier: int = PARENT
    learned: bool = False
    coins: int = 4
    payer: int = 192
    guide: int = 0
    toll: int = 0
    helper: int = 0
    street: int = 0
    cloth: int = 13
    oil: int = 12
    pies: int = 32  # prepaid bakes. Each accepted order uses fresh pies.
    warm: int = 0
    cold: int = 0
    # Two evenings are available for seeing a friend or covering the stall.
    free_evenings: int = 0


@dataclass(frozen=True)
class Plan:
    depart: int
    safeguards: int
    cover: bool


@dataclass(frozen=True)
class Sale:
    route: str
    at_gate: int
    profile: int
    arrival: int
    paid: int
    witness: int
    damage: bool


def plan(day, order, shift):
    integer(day, 1, LAST)
    if type(order) is not Order or type(shift) is not Shift:
        raise ValueError("order or shift")
    busy = day in (4, 5)
    help_given = busy and order.cover and shift.helper_accepts
    depart = 65 if order.after_bell else 35 if busy and not help_given else 15
    profile = ((SINGLE if order.parcels == 1 else 0)
               | CLOTH * order.wrap | GUIDE * order.escort
               | LAMP * order.lantern | EARLY * (depart < BELL)
               | FEE * order.cleanup)
    return Plan(depart, profile, help_given)


def sell(shop, day, order, shift, allowed, trial):
    """One final choice under the serial prefix. No fallback spends a pass."""
    route = plan(day, order, shift)
    profile = route.safeguards
    n = order.parcels
    if day in (4, 5) and not route.cover:
        shop = replace(shop, free_evenings=shop.free_evenings + 1)
    possible = (shift.present and shift.carrier_accepts and shop.pies >= n
                and (not order.escort or shift.guide_accepts)
                and (not order.wrap or (shop.cloth and (shop.carrier == PARENT or shop.learned)))
                and (not order.lantern or shop.oil))
    hire = 2 * order.escort
    expense = hire + int(route.cover)
    # Utility is net pay. Compare against the carrier's alternative use of
    # the evening. A declined order involves neither labor nor inventory.
    choices = []
    for shortcut, duration, available in (
            (False, 21, shift.road_clear),
            (True, 5, allowed and shift.lane_clear and shift.gate_staff
             and not shift.higher_ban and not shift.prefers_road)):
        price = (6 if duration < WARM_FOR else 3) * n
        cost = expense + (int(order.cleanup) if shortcut else 1)
        if (possible and available and shop.payer >= price and shop.coins >= cost
                and price - cost > shift.alternative):
            choices.append((price - cost, shortcut, price, duration))
    if not choices:
        if day in (4, 5) and route.cover:
            shop = replace(shop, free_evenings=shop.free_evenings + 1)
        return shop, Sale("decline", 0, 0, 0, 0, 0, False)
    gain, shortcut, paid, duration = max(choices)
    warm = duration < WARM_FOR
    shop = replace(shop, payer=shop.payer - paid, coins=shop.coins + gain,
                   toll=shop.toll + int(not shortcut), helper=shop.helper + route.cover,
                   street=shop.street + int(shortcut and order.cleanup),
                   guide=shop.guide + hire, cloth=shop.cloth - order.wrap,
                   oil=shop.oil - order.lantern, pies=shop.pies - n,
                   warm=shop.warm + (n if warm else 0),
                   cold=shop.cold + (0 if warm else n))
    if not shortcut:
        return shop, Sale("road", 0, 0, route.depart + duration, paid, 0, False)
    witness = 0
    if trial and shift.watched and shift.identified and shift.direct:
        witness = ROTA[(day - 1) % 6][int(route.depart >= 30)]
    return shop, Sale("trial" if trial else "lane", route.depart, profile,
                      route.depart + duration, paid, witness, shift.damaged_step)
