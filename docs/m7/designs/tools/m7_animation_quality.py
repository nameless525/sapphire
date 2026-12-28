"""S125 paired presentation receipts. Check the claims, never infer device execution."""
from hashlib import sha256
from pathlib import Path
import re
import sys

if __package__:
    from . import m7_campaign as base
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_campaign as base

# Windows are tagged in the sealed protocol, in story order. The active
# interval must cover the complete protected action, including interruptions.
WINDOWS = ("approach", "grip", "between", "mounted", "recovery")
_WINDOW_KEYS = frozenset(WINDOWS)
_QUALITY_KEYS = frozenset(("inputs_sha256", "windows"))
_ROW_KEYS = frozenset(("begin", "end", "policy", "preferred", "resident", "selected", "presented"))
PRESSURE = frozenset(("grip", "mounted"))
DIGEST = re.compile(r"[a-f0-9]{64}")
EMPTY = sha256(b"").hexdigest()
TOKEN = re.compile(r"[a-zA-Z0-9_-]{1,96}")
_TOKEN_FULLMATCH = TOKEN.fullmatch
_DIGEST_FULLMATCH = DIGEST.fullmatch
_ZERO_DIGEST = "0" * 64


def template():
    return dict(inputs_sha256=None, windows={
        key: dict(begin=None, end=None, policy=None, preferred=None, resident=None,
                  selected=None, presented=None)
        for key in WINDOWS
    })


def _check(window, row, where, degraded, mobile_low, last, valid_tokens=None):
    # Display numbers are accepted presentations on this device. They
    # may differ across takes. The authored windows and menu must match.
    begin, end, presented = row["begin"], row["end"], row["presented"]
    if (type(begin) is not int or type(end) is not int or type(presented) is not int
            or not last <= begin < end < (1 << 64) or presented != end - begin):
        raise ValueError(f"{where} requires an ordered, fully presented display interval")
    policy = row["policy"]
    if policy not in ("Uniform", "Focal") or (mobile_low and policy != "Uniform"):
        raise ValueError(f"{where} invalid framing policy for this device")
    for name in ("preferred", "resident", "selected"):
        val = row[name]
        if valid_tokens is not None and type(val) is str and val in valid_tokens:
            continue
        if type(val) is not str or not _TOKEN_FULLMATCH(val):
            raise ValueError(f"{where} invalid {name} alternative ID")
        if valid_tokens is not None:
            valid_tokens.add(val)
    if window in PRESSURE and row["preferred"] == row["resident"]:
        raise ValueError(f"{where} needs a distinct lower-cost resident alternative")
    expected = "resident" if degraded and window in PRESSURE else "preferred"
    if row["selected"] != row[expected]:
        raise ValueError(f"{where} must present the {expected} alternative")


def validate(primaries, stage, devices):
    """Check one complete primary matrix and retain only the shared input claims."""
    shape = None
    menus = {}
    valid_tokens = set()
    q_keys = _QUALITY_KEYS
    w_keys = _WINDOW_KEYS
    r_keys = _ROW_KEYS
    zero_digest = _ZERO_DIGEST
    empty_digest = EMPTY
    for key, primary in primaries.items():
        device, size, revision, arm, camera = key.split("/")
        if device not in devices or arm not in ("normal", "degraded"):
            raise ValueError(f"{stage}/{key} unknown device or presentation")
        peer = device, size, revision, camera
        path = f"{stage}/{key}/quality"
        data = primary["quality"]
        if type(data) is not dict or data.keys() != q_keys:
            if shape is None:
                shape = template()
            base.fields(data, shape, path)
        digest = data["inputs_sha256"]
        if (type(digest) is not str or len(digest) != 64 or not _DIGEST_FULLMATCH(digest)
                or digest == zero_digest or digest == empty_digest):
            raise ValueError(f"{path} requires a valid digest of nonempty inputs")
        windows = data["windows"]
        if type(windows) is not dict or windows.keys() != w_keys:
            if shape is None:
                shape = template()
            base.fields(windows, shape["windows"], path)
        previous = 0
        menu = []
        degraded = arm == "degraded"
        mobile_low = devices[device].startswith("ML/")
        for name in WINDOWS:
            row = windows[name]
            if type(row) is not dict or row.keys() != r_keys:
                if shape is None:
                    shape = template()
                base.fields(row, shape["windows"][name], f"{path}/{name}")
            _check(name, row, f"{path}/{name}", degraded, mobile_low, previous, valid_tokens)
            previous = row["end"]
            menu.append((row["policy"], row["preferred"], row["resident"]))
        members = menus.setdefault(peer, {})
        members[arm] = digest, menu
    inputs = {}
    for key, members in menus.items():
        if (members.keys() != {"normal", "degraded"}
                or members["normal"] != members["degraded"]):
            raise ValueError(f"{stage}/{'/'.join(key)} requires matching inputs and alternative menus")
        digest, menu = members["normal"]
        if digest in inputs:
            raise ValueError(f"{stage}/{'/'.join(key)} requires an input digest unique to this pair")
        # The shared bytes bind the axes and ordered alternatives. Each
        # stage reviews its own presentation treatment and display dates.
        inputs[digest] = key, tuple((p, r) for _, p, r in menu)
    return inputs


def check_inputs(stages, checks):
    """Compare declared inputs once every stage's evidence identities are known."""
    seen = {}
    for stage, inputs in stages.items():
        for digest, claim in inputs.items():
            role = checks.blobs.get(digest, checks.reserved.get(digest))
            if role is not None:
                raise ValueError(f"{stage}/{'/'.join(claim[0])} reuses {role} as shared inputs")
            if seen.setdefault(digest, claim) != claim:
                raise ValueError(f"{stage}/{'/'.join(claim[0])} reuses an input digest "
                                 "with different pairing axes or alternative menus")
