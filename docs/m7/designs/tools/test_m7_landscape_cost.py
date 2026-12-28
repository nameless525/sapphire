"""WL4a and BI4 CPU model controls. Run with --bench for host timings."""
from pathlib import Path
from statistics import median
import sys
from time import process_time_ns
import unittest

if __package__:
    from . import test_m7_biome as biome, test_m7_stream_leases as stream
else:
    if __name__ == "__main__":
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import test_m7_biome as biome
    import test_m7_stream_leases as stream


def raw_update(size, origin):
    entry, body = stream.ordered_frames(size, origin)

    def execute(reuse):
        queue = stream.Stream()
        token = queue.admit(entry, body, (), raw_only=True)
        # Force both arms, including the adverse case that admission now
        # leaves on independent reads. This fixture owns a whole bytes part.
        queue._retained = [] if reuse else None
        for _ in entry.frames:
            queue.complete(queue.issue(), body)
        queue.submit(())
        queue.fence(token)
        queue.remap(token, ())
        return queue.visible
    return execute


def terrain_window(rect):
    shape = ((-2, 4), (-2, 4))
    table = {(i,j): (7, [(i,j,k) for k in range(129**2)])
             for i in range(-2, 2) for j in range(-2, 2)}

    def execute(reuse):
        if reuse:
            return biome.gather(rect, shape, table, 7)[0]
        # Scalar reference on an already in-bounds window.
        x, z, w, h = rect
        out = []
        for j in range(z-1, z+h+1):
            v = max(-2, (j-1)//128)
            for i in range(x-1, x+w+1):
                u = max(-2, (i-1)//128)
                page = table.get((u, v))
                if page is None or page[0] != 7 or len(page[1]) != 129**2:
                    raise ValueError("unavailable page")
                out.append(page[1][129*(j-128*v)+i-128*u])
        return out
    return execute


def workloads():
    yield "64 small frames", 10, raw_update(1024, 0)
    yield "64 aligned frames", 1, raw_update(stream.LEAF, 0)
    yield "64 straddling frames", 1, raw_update(stream.LEAF, 64)
    yield "six-owner window", 20, terrain_window((-127, -127, 128, 56))
    yield "one-pixel corner", 300, terrain_window((1, 1, 1, 1))


class LandscapeCost(unittest.TestCase):
    def test_workloads_match_before_timing(self):
        for label, _, execute in workloads():
            with self.subTest(label=label):
                self.assertEqual(execute(False), execute(True))


def bench():
    print("Process CPU in microseconds per call, median of 12 alternating pairs")
    for label, calls, execute in workloads():
        if execute(False) != execute(True):
            raise ValueError(label)
        samples = ([], [])
        for i in range(12):
            for reuse in (i % 2 == 1, i % 2 == 0):
                start = process_time_ns()
                for _ in range(calls):
                    execute(reuse)
                samples[reuse].append((process_time_ns() - start) / (calls * 1000))
        print(f"{label:24} {median(samples[0]):9.2f} -> {median(samples[1]):9.2f}")


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        bench()
    else:
        unittest.main()
