"""Offline input and verdict for readback.rs. See README for the optional Metal run."""
import argparse
import json
from pathlib import Path
import struct
import sys

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from interior_light import cook, demo, view
else:
    from . import cook, demo, view


def fixture():
    fields = cook.unfold(cook.bake()[0])
    base = bytes(range(112)) + bytes(144)
    frames = []

    def add(rgb):
        frames.append(view._encode(base, view.KEYS, rgb))

    for source in range(4):
        for rows in fields:
            add([row[source] for row in rows])
    for gain in (1.0, 1/4096):
        for rows in fields:
            add([tuple(sum(channel) * gain for channel in zip(*row)) for row in rows])
    for scene in demo.examples().values():
        add(scene["rooms"])
    # Unknown tag, inactive row, both reserved words, forged huge full key,
    # no extension and rotated live keys. These are fault injections only.
    frames.append(base)
    for offset, value in ((112, 1), (116, 0x7F), (120, 1), (124, 1),
                          (128 + 16 * 7, 0xFFFFFFFF), (128 + 16 * 7, 55), (116, 0)):
        row = bytearray(frames[39])
        struct.pack_into("<I", row, offset, value)
        frames.append(bytes(row))
    frames.extend(frames[48:52])  # 32-entry binding over a 64-entry allocation
    if len(frames) != 64:
        raise ValueError("view count")
    return frames


def expected(frames):
    values = []
    for i, data in enumerate(frames):
        for x in range(64):
            raw = x if x != 63 else 0xFFFFFFFF
            color = view.lookup(data, 64 if i < 60 else 32, raw)
            values.extend((0.25,) * 3 if color is None else color)
            values.append(1.0)
    full = struct.pack("<16384f", *values)
    nearest = struct.pack("<16384e", *values)
    # All inputs finite and nonnegative. A positive overshoot of the
    # nearest value puts its predecessor immediately below the input.
    rounded = struct.unpack("<16384e", nearest)
    bits = struct.unpack("<16384H", nearest)
    downward = struct.pack("<16384H", *(code - int(h > f) for code, h, f in zip(bits, rounded, values)))
    return full, nearest, downward


def verify(actual, frames, *, direct="nearest"):
    """Keep the nearest-even gate separate from the observed conversion control."""
    if type(actual) is not bytes or len(actual) != 131072:
        raise ValueError("readback length")
    full, nearest, downward = expected(frames)
    if actual[:65536] != full:
        raise ValueError("RGBA32F mismatch")
    if actual[98304:] != nearest:
        raise ValueError("explicit packed half mismatch")
    stored = actual[65536:98304]
    wanted = {"nearest": nearest, "toward-zero": downward}[direct]
    if stored != wanted:
        raise ValueError("direct RGBA16F differs from " + direct)
    truth = struct.unpack("<16384f", full)
    report = {}
    for label, buffer in (("direct", stored), ("packed", actual[98304:])):
        vals = struct.unpack("<16384e", buffer)
        mismatch = [i for i, (a, b) in enumerate(zip(vals, struct.unpack("<16384e", nearest))) if a != b]
        report[label] = dict(channels_vs_nearest=len(mismatch), pixels_vs_nearest=len(set(i//4 for i in mismatch)),
                             unit_positive_lost=sum(f > 0 and h == 0 for f, h in zip(truth[:8192], vals)),
                             max_absolute=max(abs(f-h) for f, h in zip(truth, vals)))
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("--fixture", action="store_true")
    action.add_argument("--verify", type=Path)
    parser.add_argument("--direct", choices=("nearest", "toward-zero"), default="nearest")
    args = parser.parse_args()
    if args.fixture:
        sys.stdout.buffer.write(b"".join(fixture()))
    else:
        with args.verify.open("rb") as src:
            try:
                report = verify(src.read(131073), fixture(), direct=args.direct)
            except ValueError as failure:
                parser.exit(1, f"Readback failed. {failure}\n")
            print(json.dumps(report, indent=2))
