"""Cross-check Rust policy tables, launch traces, poses and actual Quay receipts.

Run python3 -ISB designs/tools/gangway/verify.py from the repository root.
Add --node /path/to/node for the optional Studio walking and crew checks.
Add --date to print late ticket, position and trajectory totals.
Requires the same POSIX host and native compilers as test_m7_commute.py.
"""
import argparse
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

SRC = Path(__file__).resolve().parent
sys.path.insert(0, str(SRC.parent))
from gangway import oracle, studio
from test_m7_commute import build, lines, rust


def quay(work, dated=False):
    build(work)
    trial = rust(work, SRC / "quay.rs", "quay", "commute")
    output = lines(trial, work / "protect.bin", work / "cut.bin")
    print(*output, sep="\n")
    assert len(output) == 13
    assert output[0] == "roster=1548 ramps=13 single_min_ticks=124264"

    base = dict(visits=84, empty=3, ramps=909, stops=1759, start=14021, rest=14525)
    kept = dict(base, seats=108972, turns=4348, reorder=103213, states=10700877, spans=14507785)
    sold = dict(base, seats=108971, turns=4348, reorder=103212, states=10700787, spans=14507661)
    relief = dict(kept, turns=4349, reorder=103212, spans=14507786)
    for i, (branch, expected) in enumerate((("Protect", kept), ("Sell", sold),
                                             ("Withdraw", relief), ("Decline", sold))):
        day5, day7, summary = output[3*i+1:3*i+4]
        if branch == "Protect":
            row = "rank=58 id=2147486917 ticket=1287645 due=4295118300 start=7279 finish=7783"
        elif branch == "Withdraw":
            row = "rank=59 id=2147486969 ticket=1287646 due=4295118300 start=7699 finish=8203"
        else:
            row = "rank=58 id=2147486917 absent"
        assert day5 == f"{branch} visit=12 {row}"
        switch = int(branch in ("Sell", "Withdraw"))
        assert day7 == (f"{branch} visit=18 rank=58 id={2147486917+switch} ticket=1887645 "
                        f"due=4295291100 start={7279+switch} finish={9007+switch}")
        name, *fields = summary.split()
        assert name == branch and len(fields) == len(expected)
        assert dict(token.split("=", 1) for token in fields) == {
            key: str(value) for key, value in expected.items()
        }
    evidence = lines(trial, work / "protect.bin", work / "cut.bin", "--date")
    assert len(evidence) == 8
    years = [evidence[i] for i in (0, 2, 5)]
    print(*(evidence if dated else years), sep="\n")
    common = "empty=1413 ramps=512817 grants=61643609 high=1199817 post_rank58=42370"
    assert years == [
        "envelope starts=[2256, 1374, 432] max_hold=721 fails=722 latest_stop=18924",
        "Sell visits=43800 descriptors=10 owner_rows=15480 " + common,
        "Decline visits=43800 descriptors=6 owner_rows=9288 " + common,
    ]
    for i, name in enumerate(("Sell", "Decline")):
        counts = dict(token.split("=") for token in evidence[3+3*i].split()[1:])
        assert int(counts["templates"]) == (62, 32)[i]
        assert int(counts["launch_sum"]) == 18_217_851_656_685_731_008 - i*70*42370
        assert int(counts["stop_sum"]) == 18_217_851_757_168_368_652 - i*70*42370
        assert evidence[4+3*i] == (
            f"{name} id={2147486918-i} ticket=4294987645 departure=5531703900 "
            f"launch={331902241280-i} stop={331902243008-i} at=331902241280 "
            f"x={725594112*i} z={1410554953728-69978*i}"
        )
    return trial


def studio_walk(work, node, gate, trial):
    crew = lines(trial, work / "protect.bin", work / "cut.bin", "--crew")
    assert len(crew) == 746
    path = work / "crew.txt"
    path.write_text("\n".join(crew) + "\n", encoding="ascii")
    metrics, actors = lines(node, SRC / "check-gangway-walk.cjs",
                            SRC.parent / "valley/studio/gangway-walk.js", gate, "--crew", path)
    assert json.loads(metrics)["slide"] == 0
    assert json.loads(actors) == dict(total=746, samples=395609,
                                     day5={"0/-36": 29, "0/36": 29},
                                     day7={"0/0": 58, "1/1": 69})
    print(metrics, actors, sep="\n")


if __name__ == "__main__":
    if not __debug__:
        sys.exit("This differential requires Python assertions.")
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--node", type=Path, help="trusted Node executable")
    parser.add_argument("--date", action="store_true", help="show the historical readback")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="m7-gangway-") as root:
        path = Path(root)
        executable = rust(path, SRC / "main.rs", "gate")
        print(*lines(executable))
        result = oracle.compare(executable)
        assert result == dict(cases=75, labels=2625, traces=2281, actor_samples=33634)
        print(result)
        export = studio.check(executable)
        assert export == dict(requests=853, orders=6, native=True)
        print(export)
        trial = quay(path, args.date)
        if args.node:
            studio_walk(path, args.node.absolute(), executable, trial)
