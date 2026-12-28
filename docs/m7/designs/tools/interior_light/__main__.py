"""Run python3 -ISB designs/tools/interior_light [--json] [--native]."""
import argparse
import json
from pathlib import Path
import sys

if not __package__:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from interior_light import cook, demo
else:
    from . import cook, demo


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--native", action="store_true", help="run local rustc benchmark")
    args = parser.parse_args()
    examples = demo.examples()
    accuracy = demo.accuracy()
    result = dict(rooms=cook.ROOMS, examples=examples, proof=accuracy)
    if args.native:
        result["ns_per_view"] = dict(columns=["dense", "spans", "spans_direct_open"],
                                     timings=demo.native(benchmark=True))
    if args.json:
        print(json.dumps(result, allow_nan=False, indent=2))
        return
    print("Day 3 at the quay   ·   indirect red light on each wall (linear fixture units)")
    print(" " * 15 + "".join(f"{name:>14}" for name in examples))
    for i, room in enumerate(cook.ROOMS):
        print(f"{room:15}" + "".join(f"{v['rooms'][i][0]:14.6g}" for v in examples.values()))
    print("The first shutter separates the ticket hall and waiting room.")
    print("The window lights the bay even when the lamp is out.")
    print(f"Measured table {accuracy['bytes']} B. Certified f32 error ≤ {accuracy['error']:.4g}.")
    if args.native:
        print("Local ns/view medians        dense      spans     spans with direct open")
        for label, values in result["ns_per_view"]["timings"].items():
            print(f"{label:24}" + "".join(f"{ns:11.3f}" for ns in values["median"]))


if __name__ == "__main__":
    main()
