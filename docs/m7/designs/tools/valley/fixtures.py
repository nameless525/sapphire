"""Ten authored Valley dates. The producers below are the kit's planning oracles."""
from dataclasses import dataclass, fields

if "." in __package__:
    from .. import test_m7_campaign_arcs as arcs
    from .. import test_m7_culture_discovery as discovery
    from .. import test_m7_market_routes as routes
    from .. import test_m7_market_settlement as trade
    from .. import test_m7_quest_join as quests
    from .. import test_m7_regional_ecology as ecology
else:
    import test_m7_campaign_arcs as arcs
    import test_m7_culture_discovery as discovery
    import test_m7_market_routes as routes
    import test_m7_market_settlement as trade
    import test_m7_quest_join as quests
    import test_m7_regional_ecology as ecology


def integer(name, value, low, high):
    if type(value) is not int or not low <= value <= high:
        raise ValueError(name)
    return value


def flag(name, value):
    if type(value) is not bool:
        raise ValueError(name)
    return value


def allocation(split):
    if (type(split) is not tuple or len(split) != 2 or any(type(n) is not int for n in split)
            or split not in ((4, 2), (3, 3))):
        raise ValueError("split")


@dataclass(frozen=True)
class Scenario:
    """Independent input facts and player choices, never inferred outcomes.

    The oil clock uses hours on day 3. All other dates are local winter days.
    `arrived` confirms a landing for the appointed courier. `delivered` supplies
    a separate signed acknowledgement. `alternate` reserves four travel coins.
    """
    seed: int = 7
    residents: int = 100_000
    restock: bool = True
    flood: bool = True
    permit: bool = True
    dry: bool = True
    approved: bool = True
    oil_at: int = 3
    stale: bool = False
    cancelled: bool = True
    arrived: bool = True
    delivered: bool = True
    acknowledged_at: int = 4
    previous_short: bool = True
    vote: bool = True
    staff: bool = True
    funds: int = 6
    materials: int = 2
    ridge: bool = True
    meeting: bool = True
    land: bool = True
    walkable: bool = True
    available: int = 7
    willing: int = 7
    opposed: int = 0
    readbacks: int = 63
    clerk: bool = True
    card: bool = False
    repair: bool = True
    split_customs: bool = False
    alternate: bool = False
    split: tuple = (4, 2)
    last_day: int = 9
    donor: str = "Kit"
    support: bool = True
    disclose: bool = True
    run: int = 1
    branch: int = 1

    def __post_init__(self):
        for field in fields(self):
            if field.type is bool:
                flag(field.name, getattr(self, field.name))
        integer("seed", self.seed, 0, 2**32 - 1)
        integer("run", self.run, 1, 2**64 - 1)
        integer("branch", self.branch, 1, 2**32 - 1)
        integer("residents", self.residents, 100_000, 100_000)
        integer("oil_at", self.oil_at, 2, 5)
        integer("acknowledged_at", self.acknowledged_at, 4, 5)
        integer("last_day", self.last_day, 9, 10)
        integer("funds", self.funds, 0, 6)
        integer("materials", self.materials, 0, 2)
        integer("available", self.available, 0, 7)
        integer("willing", self.willing, 0, 7)
        integer("opposed", self.opposed, 0, 7)
        integer("readbacks", self.readbacks, 0, 63)
        allocation(self.split)
        if type(self.donor) is not str or self.donor not in ("Kit", "Maren"):
            raise ValueError("donor")


def scenario(**options) -> Scenario:
    return Scenario(**options)


FACTORS = ("restock", "flood", "permit", "delivered", "previous_short", "vote", "staff",
           "materials", "split", "last_day")


def variant(mask: int) -> Scenario:
    """A point of the 1,024-history Studio sweep, in increasing bit order."""
    integer("variant", mask, 0, (1 << len(FACTORS)) - 1)
    values = {name: bool(mask & (1 << i)) for i, name in enumerate(FACTORS)}
    values["materials"] = 2 if values["materials"] else 1
    values["split"] = (4, 2) if values["split"] else (3, 3)
    values["last_day"] = 9 if values["last_day"] else 10
    return Scenario(**values)
