"""Full CPU payload comparison against the independent GVP1 byte oracle."""
from io import BytesIO
from pathlib import Path
from struct import pack
import subprocess
import sys
import unittest

if __package__:
    from . import test_m7_grid_planes as gp
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_grid_planes as gp


def _input(draws):
    # The Python gate has already checked the revision and epoch of every role.
    for slot, draw in enumerate(draws):
        first = draw.streams[0]
        yield pack("<3Q", first.device_epoch, draw.generation, first.revision)
        yield draw.record
        for stream in draw.streams:
            yield stream.data
        yield gp.split._tail(slot)


def _bindings():
    for _, local in gp.LOCATIONS:
        c = gp.SURFACE + local*gp.RECORD_SIZE
        yield gp.BASES.pack(gp.TAG | c, c+4, 0)


def _verify(output, slabs):
    for slab in slabs:
        if output.read(len(slab)) != slab:
            raise ValueError("native slab mismatch")
    for binding in _bindings():
        if output.read(len(binding)) != binding:
            raise ValueError("native base mismatch")
    if output.read(1):
        raise ValueError("unexpected trailing bytes")


class NativeGridPayload(unittest.TestCase):
    def test_every_base_and_byte_checked(self):
        slabs = (b"one", b"two")
        payload = b"".join(slabs) + b"".join(_bindings())
        _verify(BytesIO(payload), slabs)
        for i in (0, 5, 6, len(payload)-1):
            changed = bytearray(payload)
            changed[i] ^= 1
            with self.assertRaises(ValueError):
                _verify(BytesIO(changed), slabs)
        for invalid in (payload[:-1], payload+b"\0"):
            with self.assertRaises(ValueError):
                _verify(BytesIO(invalid), slabs)


def check(binary, timing):
    indices, draws = gp.m.roster()
    modes = ["fixed", "early", "controls"]
    if timing:
        modes.append("benchmark")
    for mode in modes:
        # images() performs the independent wide-index, roster and schedule gates.
        # Compare only the six changed destinations and existing draw offsets.
        expected = gp.images(mode, indices=indices, draws=draws)[:6] if mode in gp.CARRIERS else None
        with subprocess.Popen([binary, "--"+mode], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
            with child.stdin:
                for span in _input(draws):
                    child.stdin.write(span)
            if expected is not None:
                _verify(child.stdout, expected)
            elif mode == "benchmark":
                print(child.stdout.read().decode("ascii"), end="")
            elif child.stdout.read(1):
                raise ValueError("unexpected publication in refusal checks")
            if child.wait():
                raise ValueError("native grid check failed")
        del expected
    print("GVP1 matched 2 schedules, 4292608 slab bytes and 80 base triples each.")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--native"]:
        import argparse
        parser = argparse.ArgumentParser(allow_abbrev=False)
        parser.add_argument("--native", type=Path, required=True)
        parser.add_argument("--benchmark", action="store_true")
        args = parser.parse_args()
        check(args.native.resolve(strict=True), args.benchmark)
    else:
        unittest.main()
