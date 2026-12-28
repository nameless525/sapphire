"""Cross-check both recorded host runs and the saved ordinary input law."""
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_incident_frontier as incident
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_incident_frontier as incident


class SparseCensus(unittest.TestCase):
    def test_saved_inputs_qualify_and_all_three_empty_outputs_are_written(self):
        j, eco = incident.j, incident.prefix.eco
        opening = tuple(incident.prefix.TOTAL.iter_unpack(incident.prefix.NATIVE))
        self.assertEqual(len(opening), 256)
        self.assertEqual(incident.native.KEYS, tuple(range(128, 138)))
        self.assertEqual(incident.GROWTH.rates[0], 1 << 15)
        self.assertEqual(incident.GROWTH.interactions[0], (0, -971, 0, 0))
        eligible = []
        for start in range(0, 256, 32):
            ordinary = [k for k in range(start, start+32) if k not in incident.native.KEYS]
            eligible.append(len(ordinary))
            for k in ordinary:
                self.assertTrue(j.exact(opening[k], (k, 0, 0, 0)))
                self.assertEqual(incident.GROWTH.capacities[k][0], 6*eco.Q)
                term = eco.Q//2 - ((k*10922) >> 17)
                expected = (min(6*eco.Q, max(0, k + ((k*term) >> 16))), 0, 0, 0)
                oracle = tuple(eco.step(x, rate, limit, row, opening[k])
                               for x, rate, limit, row in zip(opening[k], incident.GROWTH.rates,
                                   incident.GROWTH.capacities[k], incident.GROWTH.interactions))
                self.assertEqual(expected, oracle)
        self.assertEqual(eligible, [32]*4 + [22] + [32]*3)
        self.assertEqual(3*sum(eligible), 738)

    def test_recorded_tables(self):
        root = Path(__file__).resolve().parent / "locked_census"
        lines = (root / "sparse.txt").read_text(encoding="ascii").splitlines()
        families = ("saved", "dense", "producer", "alternating", "first", "last")
        runs = []
        for line in lines:
            if line.startswith("Darwin "):
                runs.append({})
            elif line.split()[0] in families and line.split()[1] in ("scalar-detail", "442-detail"):
                name, arm, base, p95, high, trial, tail, worst, delta = line.split()
                self.assertNotIn((name, arm), runs[-1])
                self.assertTrue(0 < float(base) <= float(p95) <= float(high))
                self.assertTrue(0 < float(trial) <= float(tail) <= float(worst))
                runs[-1][name, arm] = base, trial, delta.replace("-", "−")
        self.assertEqual(len(runs), 2)
        self.assertEqual([len(run) for run in runs], [12, 12])
        self.assertEqual(sum("20 fixtures x 2 route verdicts x 4 arms matched" in line for line in lines), 12)
        table = (root / "README.md").read_text(encoding="utf-8").split("### Ordinary rows with only producers")[1]
        for family in families:
            first, second = [run[family, "442-detail"] for run in runs]
            self.assertIn(f"| {first[0]} → {first[1]} | {first[2]} / {second[2]} |", table)


if __name__ == "__main__":
    unittest.main()
