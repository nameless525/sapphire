"""Offline Studio views at the quay. No diagnostic history crosses into the lamp input."""
from pathlib import Path
import platform
import shutil
from statistics import median
import struct
import subprocess
from tempfile import TemporaryDirectory

from . import cook, view
if "." in __package__:
    from .. import valley
    from ..valley import visibility
else:
    import valley
    from valley import visibility


def examples():
    boards = tuple(visibility.LocalView("quay") for _ in range(2))
    lane = view.Pilot(boards).views[0]
    paid = valley.start().advance(3)
    missed = valley.start(valley.scenario(oil_at=4)).advance(3)
    cuts = (("paid_open", paid, 7, view.NIGHT),
            ("paid_shut", paid, 6, view.NIGHT),
            ("missed_open", missed, 7, view.NIGHT),
            ("blue_window", missed, 7, (view.WHITE, view.OFF, view.OFF)))
    out = {}
    for release, (name, owner, doors, ambient) in enumerate(cuts, 1):
        stamp = visibility.Stamp("quay", 1, 1, 3, 1, release, 1, release)
        boards[0].publish(stamp, owner)
        cut = view.Cut(stamp, visibility.Ready(stamp, 1, True), 1, True, doors, ambient)
        ticket = lane.prepare(cut)
        ubo = lane.submit(ticket, cut)
        if not ubo or not lane.present(ticket, cut):
            raise ValueError("unavailable local view")
        out[name] = dict(lamp=visibility.local_board(owner, "quay")["lamp"], doors=doors,
                         rooms=tuple(view.lookup(ubo, 64, key) for key in view.KEYS))
        lane.retire(ticket)
    return out


def accuracy():
    """Compare one uniform zone per room to the split model on the bound walls."""
    data, proof = cook.bake()
    maps = cook.unfold(data)
    worst = (0,)
    for m in range(8):
        for c in range(3):
            fine = cook.solve(*cook.patches(m, c))
            uniform = cook.solve(*cook.patches(m, c, split=False))
            for i, row in enumerate(uniform):
                for k, x in enumerate(row):
                    ref = fine[2 * i][k]
                    if cook.f32(ref) != maps[m][i][k][c]:
                        raise ValueError("fine receiver mismatch")
                    worst = max(worst, (abs(x - ref), m, i, k, c, x, ref))
    values = [v for m in maps for row in m for rgb in row for v in rgb if v > 0]
    error, mask, room, source, channel, approx, fine = worst
    return dict(bytes=len(data), min_d=float(min(b.min_d for b in proof)),
                q=float(max(b.q for b in proof)), peak=float(max(b.peak for b in proof)),
                residual=float(max(b.residual for b in proof)), error=float(max(b.error for b in proof)),
                relative=float(max(b.relative for b in proof)),
                positives=len(values), lost_f16=sum(struct.pack("<e", v) == bytes(2) for v in values),
                worst_uniform=dict(error=float(error), mask=mask, room=room, source=source,
                                   channel=channel, uniform=float(approx), split=float(fine)))


def native(*, benchmark=False):
    """Compare the same 256 tails, or report warmed throughput in ns per view."""
    with TemporaryDirectory() as tmp:
        rustc = shutil.which("rustc") or Path.home() / ".cargo/bin/rustc"
        flags = [rustc, "--edition=2021", "-O", "-D", "warnings", "-C", "overflow-checks=yes",
                 "-C", "llvm-args=-fp-contract=off"]
        if platform.machine().lower() in ("x86_64", "amd64"):
            flags.extend(["-C", "target-feature=-fma"])
        exe = Path(tmp) / "quay"
        subprocess.run([*flags, Path(__file__).with_name("native.rs"), "-o", exe],
                       check=True, timeout=120)
        raw = struct.pack("<8I", *view.KEYS) + cook.bake()[0]
        binary = [exe, "--bench"] if benchmark else [exe]
        output = subprocess.check_output(binary, input=raw, timeout=60)
    if not benchmark:
        return output
    rows = {}
    for line in output.decode("ascii").splitlines():
        mode, _, *ns = line.split()
        rows.setdefault(mode, []).append(list(map(float, ns)))
    return {name: dict(median=list(map(median, zip(*series))), samples=series)
            for name, series in rows.items()}
