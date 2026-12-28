"""GVP1 trial for the exact M7 static grid. No general packing or live admission.

The price and calendar paths use a frozen successful input. The independent
byte replay and actual shader ceilings remain mandatory before activation.
"""
from pathlib import Path
import json
import sys
from typing import NamedTuple

if __package__:
    from . import m7_split_transfer as s, m7_floor as floor
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_split_transfer as s
    import m7_floor as floor


m, g, w = s.m, s.g, s.w
Frame = s.Frame
# Four pages of host conversion scratch in addition to the grid control.
# Another two for three independent 80 x 128 B records (30,720 B).
EXTRA = 6*w.PAGE
SLAB_DIGEST = bytes.fromhex("ad8bdbb4691df675990412034a843af130bbabf7eb778c286551cf6a0ad9b5f3")


class Permit(NamedTuple):
    split: s.Permit
    layout: bytes
    revision: int
    digest: bytes             # six ordered slabs, index proof still separate
    extents: tuple
    scratch: int
    dormant: bool             # no submitted or in-flight draw reads unfinished bytes
    reader: bool              # all sites and bindings approved for this boot
    matched: bool             # original source pins, host and shader results match


def permit(kind):
    """An assumed successful approval on one named fixture for sizing only."""
    return Permit(s.permit(kind), b"GVP1", 7, SLAB_DIGEST,
                  (507904, 475136, 311296, 868352, 1064960, 1064960),
                  EXTRA, True, True, True)


def plan(grant, *, transfer=None, source_releases=None, penalty=0):
    if (type(grant) is not Permit or len(grant) != len(Permit._fields)
            or type(grant.split) is not s.Permit or not grant.split
            or not s._same(grant, permit(grant.split.kind))
            or grant.extents != m.GRID_EXTENTS or m.GRID_BYTES != 4_931_584):
        raise ValueError("unapproved grid drawing or storage plan")
    return s._calendar(grant.split, transfer=transfer, source_releases=source_releases,
                       penalty=penalty, packed=True)


def assess(grant, receipts, releases, *, source_releases, drains=(), penalty=0, extra=0,
           pressure=m.r.ml.GUARD, other=s.HI0, mandatory=s.MANDATORY, transfer=None,
           floor_banks=0):
    """Only after an exact source, private writer and reader approval.

    Keep the original asset, worker and publication obligations, even when
    the payload is small. A failed grid qualification supplies no discounts.
    """
    if source_releases is None:
        raise BufferError("missing terminal evidence")
    if any(type(x) is not int or not 0 <= x < 2**64 for x in (extra, pressure, floor_banks)):
        raise ValueError("invalid grid cost")
    want = plan(grant, transfer=transfer, source_releases=source_releases, penalty=penalty)
    added = grant.scratch
    native = 0
    if floor_banks:
        charges = floor.charges(floor_banks)
        added += charges["total_addition"]
        native = charges["native_output"]
    q = s._assess(grant.split, receipts, want, releases, drains=drains,
                  extra=extra+added, pressure=pressure, other=other, mandatory=mandatory,
                  reserve_outputs=native, packed=True)
    return dict(q, additional=added, floor_banks=floor_banks, slabs=grant.extents,
                reserved=m.GRID_BYTES, index_bytes=g.NARROW)


def quote(kind="early", *, releases=None, **options):
    grant = permit(kind)
    if releases is None:
        releases = m.example_releases(m.timeline())
    return assess(grant, plan(grant), releases, source_releases=m.source_examples(), **options)


def report(*, extra=0, pressure=m.r.ml.GUARD):
    opts = dict(extra=extra, pressure=pressure)
    hot = quote(floor_banks=1, **opts)
    delayed = tuple(r._replace(released=m.FINISH) for r in m.example_releases(m.timeline()))
    return dict(early=quote(**opts), fixed=quote("fixed", **opts), hot=hot,
                hot_after_both=quote(floor_banks=1, drains=m.example_drains(), **opts)["settled"],
                hot_all_old=quote(floor_banks=1, releases=delayed, **opts)["loading"],
                hot_three_banks=quote(floor_banks=3, **opts)["loading"])


if __name__ == "__main__":
    print(json.dumps(report(), indent=2, sort_keys=True))
