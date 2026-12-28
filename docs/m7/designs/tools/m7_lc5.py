"""D44 LC5 scalar wire contract. The live wheel and D28 totals stay outside a cohort."""
from struct import Struct


LC5_COHORT44_STRUCT = Struct("<36sHBBHH")
CAP_U24_MAX = 255 << 16
MAX_HABITATS = 10
MAX_SEASON = 0xFFFF


def _uint(value, maximum, name):
    if type(value) is not int or not 0 <= value <= maximum:
        raise ValueError(f"invalid LC5 {name}")
    return value


def _identity(realm, key, season, slot):
    _uint(realm, 65534, "realm")
    _uint(key, 255, "habitat")
    _uint(season, MAX_SEASON, "season")
    _uint(slot, MAX_HABITATS - 1, "wheel slot")


def pack_lc5_cohort44(lanes_u24, realm, habitat_key, cover, pollinated, season,
                      page_base_season, hhtw_slot):
    """Pack (OY, FY, FA) per species. The old page-base argument can only be zero."""
    _identity(realm, habitat_key, season, hhtw_slot)
    _uint(page_base_season, 0, "season base")
    _uint(cover, 2, "cover")
    if type(pollinated) is not bool:
        raise ValueError("invalid LC5 pollination")
    if type(lanes_u24) not in (tuple, list) or len(lanes_u24) != 12:
        raise ValueError("expected 12 u24 lanes")
    body = bytearray()
    for i in range(0, 12, 3):
        total = 0
        for n in lanes_u24[i:i + 3]:
            total += _uint(n, CAP_U24_MAX, "cohort")
            body.extend(n.to_bytes(3, "little"))
        if total > CAP_U24_MAX:
            raise ValueError("LC5 lane exceeds maximum capacity")
    return LC5_COHORT44_STRUCT.pack(body, realm, habitat_key, cover | (pollinated << 7),
                                    season, hhtw_slot)


def unpack_lc5_cohort44(raw, totals, *, realm, key, hhtw_slot, season, cap=CAP_U24_MAX):
    """Check the independent roster and clock, then reconstruct (OA, OY, FA, FY)."""
    _identity(realm, key, season, hhtw_slot)
    _uint(cap, CAP_U24_MAX, "capacity")
    if (not isinstance(raw, (bytes, bytearray, memoryview)) or not memoryview(raw).c_contiguous
            or memoryview(raw).nbytes != LC5_COHORT44_STRUCT.size
            or type(totals) not in (tuple, list) or len(totals) != 4):
        raise ValueError("invalid LC5 row size")
    body, saved_realm, saved_key, flags, ordinal, slot = LC5_COHORT44_STRUCT.unpack(raw)
    if (saved_realm, saved_key, ordinal, slot) != (realm, key, season, hhtw_slot):
        raise ValueError("wrong LC5 owner, season or wheel slot")
    if flags & 0x7F > 2:
        raise ValueError("invalid LC5 cover or reserved flags")
    lanes = []
    for i, total in enumerate(totals):
        oy, fy, fa = (int.from_bytes(body[j:j + 3], "little") for j in range(i * 9, i * 9 + 9, 3))
        oa = _uint(total, cap, "BS1 total") - (oy + fy + fa)
        if oa < 0:
            raise ValueError("LC5 partition exceeds BS1 total")
        lanes.append((oa, oy, fa, fy))
    return tuple(lanes), flags & 3, bool(flags & 0x80)
