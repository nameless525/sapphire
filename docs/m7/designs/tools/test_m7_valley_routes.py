"""WS2 private route DAG. Run with --bench for cold and warm host samples."""
from dataclasses import fields, replace
from hashlib import sha256
from itertools import product
import json
from pathlib import Path
import platform
from random import Random
import re
import shutil
from struct import pack
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import process_time_ns
import unittest

if __package__:
    from .fp_gate import fused
    from .valley import market, routes as dag
    from .valley.fixtures import routes as oracle
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from fp_gate import fused
    from valley import market, routes as dag
    from valley.fixtures import routes as oracle


POLICY = dag.Policy(world=1, epoch=1, grants=1, endpoints=1, profile=1, clock=1)
QUAY = (1, 3, 4, 5, 6, 7, 8, 9)
JUNCTION = tuple(range(258, 266))
SRC = Path(__file__).resolve().parent / "route_dag"
RUSTC = shutil.which("rustc") or str(Path.home() / ".cargo/bin/rustc")
FLAGS = ["--edition=2021", "-O", "-Dwarnings", "-Coverflow-checks=yes", "--cfg=dense_control",
         "-Cembed-bitcode=no", "-Cllvm-args=-fp-contract=off"]
if platform.machine().lower() in ("x86_64", "amd64"):
    FLAGS.append("-Ctarget-feature=-fma")


def closures(bits):
    for m in range(1 << len(bits)):
        yield frozenset(e for i, e in enumerate(bits) if m & (1 << i))


def compile_market(cut, bits, **options):
    return dag.compile_routes(cut.roads, tuple(s.node for s in cut.sellers), bits,
                              POLICY, **options)


def chain(nodes, weight=1):
    rows = [()] + [((u - 1, weight, u),) for u in range(1, nodes)]
    return oracle.Opening(tuple(rows), (oracle.Seller(1, nodes - 1),), dusk=dag.U64)


def ladder():
    # Every closed gate forces one different edge into the winning witness.
    roads = [()] * 16
    for u in range(1, 9):
        roads[u] = ((u - 1, 0, u), (u - 1, 1, u + 8))
    return oracle.Opening(tuple(roads), (oracle.Seller(1, 8),))


def controls():
    yield "nearby", chain(8)._replace(sellers=(oracle.Seller(1, 1),)), (1,)
    yield "quay", oracle.district(), QUAY
    yield "ladder", ladder(), tuple(range(1, 9))
    yield "junction", oracle.pressure(), JUNCTION
    cut = oracle.pressure()
    sellers = list(cut.sellers)
    Random(724).shuffle(sellers)
    yield "entries", cut._replace(sellers=tuple(sellers)), (1, 2, 3, 4, *JUNCTION[:4])
    yield "long", chain(4096, (1 << 32) - 1), (1, 4095)


def dense_control(family):
    """Comparison only. One direct table per distinct variable suffix.

    Share every fixed prefix, leaf and witness just as in QRY1. Only replace
    the decisions. The original DAG remains the independent restore input.
    """
    roots, heads, _, leaves = family._decoded
    tables = {}
    for source, ref in roots.items():
        if dag.PREFIX <= ref < dag.TERMINAL:
            ref = heads[ref ^ dag.PREFIX][2]
        if ref < dag.PREFIX:
            tables.setdefault(ref, source)
    remap = {ref: i for i, ref in enumerate(tables)}
    start = dag.HEADER.size + dag.LEAF.size * len(leaves)
    wire = bytearray(family.wire[:start])
    wire[:4] = b"QRT1"
    dag.WORD.pack_into(wire, 8, len(tables))
    for u, ref in roots.items():
        wire.extend(dag.ROOT.pack(u, remap.get(ref, ref)))
    for weight, edge, ref in heads:
        wire.extend(dag.HEAD.pack(weight, edge, remap.get(ref, ref)))
    for source in tables.values():
        for mask in range(1 << len(family.bits)):
            _, leaf, _ = dag._resolve(family._decoded, source, mask)
            wire.extend(dag.WORD.pack(dag.TERMINAL | leaf))
    for _, _, path in leaves:
        for e in path:
            wire.extend(dag.WORD.pack(e))
    wire.extend(bytes(-len(wire) % 64))
    if len(wire) > dag.MAX_ROM:
        raise dag.Capacity("dense control")
    return bytes(wire)


def transport(cut, f):
    """Test input alone. QRY1 excludes the control graph, second copy and answers."""
    def ids(values):
        return pack("<H" + "H" * len(values), len(values), *values)

    canonical = dag.compile_routes(cut.roads, f.origins[::-1], f.bits[::-1], POLICY)
    data = bytearray(pack("<I", len(f.wire)) + f.wire + canonical.wire)
    table = dense_control(f)
    data.extend(pack("<I", len(table)) + table + dense_control(canonical))
    data.extend(pack("<32s6Q", dag._graph_id(cut.roads), *POLICY.values()))
    data.extend(ids(f.bits))
    data.extend(pack("<H", len(cut.roads)))
    for row in cut.roads:
        data.extend(pack("<H", len(row)))
        for arc in row:
            data.extend(pack("<HIH", *arc))
    data.extend(pack("<H", len(cut.sellers)))
    for seller in cut.sellers:
        data.extend(pack("<QHQQ", *seller))
    masks = list(closures(f.bits))
    Random(2407).shuffle(masks)
    data.extend(pack("<H", len(masks)))
    for i, closed in enumerate(masks):
        q = cut._replace(now=i % 4, closed=closed)
        expected = dag.rank(f, q, POLICY).rows
        data.extend(pack("<QQ", q.now, q.dusk) + ids(sorted(closed)))
        data.extend(pack("<H", len(expected)))
        for row in expected:
            data.extend(pack("<QHHQ", *row))
    return data


def native(timed):
    with TemporaryDirectory() as temp:
        exe = Path(temp) / "routes"
        subprocess.run([RUSTC, *FLAGS, "--crate-type=lib", "--crate-name=route_dag",
                        "--emit=link,obj,asm", "--out-dir", temp, SRC / "kernel.rs"],
                       check=True, timeout=120)
        if fused.ANYWHERE.search((Path(temp) / "route_dag.s").read_text("utf-8")):
            raise ValueError("fused route instruction")
        if shutil.which("nm"):
            symbols = subprocess.check_output(["nm", "-u", Path(temp) / "route_dag.o"],
                                              text=True, timeout=30)
            if (fused.BANNED_LIBM.search(symbols)
                    or re.search(r"malloc|calloc|realloc|rust_alloc|rust_dealloc", symbols)):
                raise ValueError("allocation or math dependency")
        subprocess.run([RUSTC, *FLAGS, "--extern", f"route_dag={temp}/libroute_dag.rlib",
                        SRC / "main.rs", "-o", exe], check=True, timeout=120)
        for name, cut, bits in controls():
            cold = []
            for _ in range(5 if timed else 1):
                start = process_time_ns()
                family = compile_market(cut, bits)
                cold.append(process_time_ns() - start)
            command = [exe, "--bench" if timed else "--check"]
            text = subprocess.check_output(command, input=transport(cut, family), timeout=120)
            first, *rows = text.decode("ascii").splitlines()
            key, count, view, ranking, suffix = first.split()
            if (key != "checked" or int(count) != family.work.probes
                    or len(rows) != (50 if timed else 0)):
                raise ValueError("native route coverage")
            batches, pressure = [], []
            for i, line in enumerate(rows):
                tag, *values = line.split()
                batch = list(map(int, values))
                if (tag != ("batch" if i < 25 else "pressure") or len(batch) != 6
                        or batch[0] < 1 or min(batch) < (1 if i < 25 else 0)):
                    raise ValueError("incomplete route sample")
                (batches if i < 25 else pressure).append(batch)
            yield dict(case=name, rom=len(family.wire), work=family.work._asdict(),
                       table_rom=len(dense_control(family)),
                       view=int(view), ranking=int(ranking), suffix=int(suffix),
                       cook_cpu_ns=cold, batches=batches, pressure=pressure)


def report():
    sources = [*SRC.glob("*.rs"), Path(__file__), Path(dag.__file__)]
    hashes = {p.name: sha256(p.read_bytes()).hexdigest() for p in sources}
    rows = list(native(True))
    if hashes != {p.name: sha256(p.read_bytes()).hexdigest() for p in sources}:
        raise ValueError("route sources changed")
    print(json.dumps(dict(host=platform.platform(), python=platform.python_version(),
                          rustc=subprocess.check_output([RUSTC, "-Vv"], text=True).strip(),
                          flags=FLAGS, sources=hashes, cases=rows,
                          columns=["rankings", "reverse_ns", "warm_ns", "rebind_ns",
                                   "table_warm_ns", "table_rebind_ns"])))


class ValleyRoutes(unittest.TestCase):
    def test_native_decode_all_labels_and_rankings(self):
        rows = list(native(False))
        self.assertEqual([r["case"] for r in rows],
                         ["nearby", "quay", "ladder", "junction", "entries", "long"])
        self.assertEqual(sum(r["work"]["probes"] for r in rows), 132_614)

    def test_quay_all_masks_release_and_exclusive_dusk(self):
        cut = oracle.district()
        family = compile_market(cut, QUAY)
        self.assertEqual((family.work.nodes, family.work.leaves, family.work.words,
                          family.work.probes, len(family.wire)), (8, 7, 8, 1280, 320))
        count = 0
        for closed in closures(QUAY):
            opening = cut._replace(closed=closed)
            route = dag.lookup(family, opening, POLICY, 1)
            expected = ((7, 3) if not closed.intersection((7, 3)) else
                        (9, 1) if not closed.intersection((9, 1)) else ())
            self.assertEqual(route.path, expected)
            self.assertEqual(route.key, oracle.forward(opening, 1)[0])
            for now, dusk in product(range(4), (3, 4, 10)):
                q = opening._replace(now=now, dusk=dusk)
                got = dag.rank(family, q, POLICY)
                self.assertEqual(got.rows, oracle.scalar(q)[0])
                self.assertEqual((got.sources, got.guards), (5, 0))
                count += 1
        self.assertEqual(count, 3072)

    def test_rank_rechecks_all_lots_and_will_not_drop_an_uncovered_seller(self):
        c = oracle.district()._replace(now=2)
        f = compile_market(c, (1, 3))
        original = dag.rank(f, c, POLICY)
        self.assertEqual((original.rows[0], original.witness_reads), ((1, 2, 7, 8), 6))
        for sellers in (c.sellers[::-1], c.sellers[:-1] + (oracle.Seller(8, 1, stock=0),),
                        c.sellers + (oracle.Seller(3, 1),), ()):
            q = c._replace(sellers=sellers)
            self.assertEqual(dag.rank(f, q, POLICY).rows, oracle.scalar(q)[0])
        q = c._replace(sellers=c.sellers + (oracle.Seller(9, 2, free_at=3),))
        self.assertIsNone(dag.rank(f, q, POLICY))
        q = q._replace(now=3)
        self.assertEqual(market.solve(q, reference=False, families=f, policy=POLICY),
                         market.solve(q, reference=False))
        self.assertEqual(oracle.scalar(q)[0][0][-1], 9)
        self.assertIsNone(dag.rank(f, c._replace(sellers=(oracle.Seller(1, 1),) * 257), POLICY))

    def test_symbolic_paths_match_204800_forward_labels_including_suffix_ties(self):
        rng = Random(244)
        total = 0
        for _ in range(100):
            rows = [[] for _ in range(8)]
            edges = {}
            for e in range(17):
                u, v, w = rng.randrange(8), rng.randrange(8), rng.randrange(4)
                rows[u].append((v, w, e))
                edges[e] = u, v
            cut = oracle.Opening(tuple(map(tuple, rows)), ())
            gates = tuple(rng.sample(range(17), 8))
            family = dag.compile_routes(cut.roads, tuple(range(8)), gates, POLICY)
            for closed in closures(gates):
                q = cut._replace(closed=closed)
                keys = [oracle.forward(q, u)[0] for u in range(8)]
                for u, key in enumerate(keys):
                    route = dag.lookup(family, q, POLICY, u)
                    self.assertEqual((route.source, route.key), (u, key))
                    self.assertLessEqual(route.decisions, 8)
                    self.assertEqual(len(route.path), key[1] if key else 0)
                    if key:
                        current = u
                        for e in route.path:
                            self.assertNotIn(e, closed)
                            self.assertEqual((edges[e][0], e), (current, keys[current][2]))
                            current = edges[e][1]
                        self.assertEqual(current, 0)
                    total += 1
        self.assertEqual(total, 204_800)

    def test_shared_junction_retains_each_supplier_first_edge(self):
        c = oracle.pressure()
        f = compile_market(c, JUNCTION)
        self.assertEqual(f.work, dag.Work(6152, 9980, 6133, 9980, 256, 8, 9, 18, 65536, 8))
        self.assertEqual(len(f.wire), 3456)
        for i, closed in enumerate(closures(JUNCTION)):
            q = c._replace(closed=closed)
            v = next(v for v in range(258, 267) if v not in closed)
            route = dag.lookup(f, q, POLICY, 256)
            self.assertEqual(route.path, (256, v, 4096 + v))
            got = dag.rank(f, q, POLICY)
            self.assertEqual(got.rows, tuple((3, 3, i, i) for i in range(1, 5)))
            self.assertEqual((got.sources, got.witness_reads, got.decisions),
                             (256, 768, 256 * min(v - 257, 8)))
            if i in (0, 17, 127, 255):
                self.assertEqual(got.rows, oracle.solve(q)[0])

    def test_old_policy_changed_weight_and_unlisted_road_require_full_fallback(self):
        c = oracle.district()._replace(now=2)
        f = compile_market(c, (1, 3))
        def rejected(q, policy):
            self.assertIsNone(dag.rank(f, q, policy))
            self.assertIsNone(dag.lookup(f, q, policy, 1))
            self.assertEqual(market.solve(q, reference=False, families=f, policy=policy),
                             market.solve(q, reference=False))
        for pin in fields(POLICY):
            rejected(c, replace(POLICY, **{pin.name: dag.U64}))
        rejected(c._replace(closed=frozenset((9,))), POLICY)
        for road in ((), ((0, 0, 8),), ((0, 8, 8),), ((1, 7, 8),),
                     ((0, 7, 8), (0, 0, 11))):
            q = c._replace(roads=c.roads[:-1] + (road,))
            rejected(q, POLICY)
            with self.assertRaisesRegex(ValueError, "wire"):
                dag.restore(f.wire, q.roads, f.origins, f.bits, POLICY)
        # A physically restored copy pays the graph check. No old winner survives.
        copy = c._replace(roads=tuple(list(c.roads)))
        self.assertEqual(dag.rank(f, copy, POLICY).guards, 8)
        for closed, first in (((), 7), ((3,), 9), ((1, 3), None), ((), 7)):
            q = copy._replace(closed=frozenset(closed))
            route = dag.lookup(f, q, POLICY, 1)
            self.assertEqual(route.key and route.key[2], first)

    def test_restore_accepts_only_the_exact_canonical_bytes(self):
        c = oracle.district()
        f = compile_market(c, (1, 3))
        self.assertEqual(len(f.wire), 256)
        def load(data):
            return dag.restore(data, c.roads, f.origins[::-1], (3, 1), POLICY)
        self.assertEqual(load(f.wire), f)
        for wire in (None, b"", f.wire[:-1], f.wire + b"\0", bytearray(f.wire)):
            with self.assertRaisesRegex(ValueError, "wire"):
                load(wire)
        for i in range(len(f.wire)):
            wire = bytearray(f.wire)
            wire[i] ^= 1
            with self.assertRaisesRegex(ValueError, "wire"):
                load(bytes(wire))

    def test_closed_interrupted_chain_and_reopening(self):
        c = chain(2048)
        roads = [*c.roads[:1801], ((1800, 1, 1801), (0, 1, 2048))] + [()] * 246
        c = c._replace(roads=tuple(roads), sellers=(oracle.Seller(1, 1801),))
        f = compile_market(c, (2048,))
        old = c._replace(closed=frozenset((2048,)))
        interrupted = oracle.batch(old)
        self.assertIn(1800, next(interrupted)[:2])
        interrupted.close()
        self.assertEqual(dag.lookup(f, old, POLICY, 1801).key, (1801, 1801, 1801))
        self.assertEqual(dag.lookup(f, c, POLICY, 1801).key, (1, 1, 2048))
        self.assertEqual(dag.rank(f, c, POLICY).rows, oracle.solve(c)[0])

    def test_full_width_and_weight_revisions(self):
        c = chain(4096, 2**32 - 1)
        f = dag.compile_routes(c.roads, (0, 255, 256, 4095), (), POLICY)
        for u in f.origins:
            got = dag.lookup(f, c, POLICY, u)
            self.assertEqual(got.key, (u * (2**32 - 1), u, u))
        self.assertEqual(dag.rank(f, c._replace(now=dag.U64-1), POLICY).rows, ())
        for n in (16, 17):
            q = c._replace(roads=chain(4096).roads[:n+1] + c.roads[n+1:])
            self.assertIsNone(dag.lookup(f, q, POLICY, 4095))
        for seconds in (65534, 65535):
            q = chain(8, seconds)
            g = dag.compile_routes(q.roads, (1,), (), POLICY)
            self.assertEqual(dag.lookup(g, q, POLICY, 1).key, (seconds, 1, 1))

    def test_dense_diagram_and_bounded_rejection(self):
        c = ladder()
        bits = tuple(range(1, 9))
        f = compile_market(c, bits)
        self.assertEqual((f.work.depth, f.work.nodes, f.work.leaves), (8, 255, 256))
        for closed in closures(bits):
            q = c._replace(closed=closed)
            expected = tuple(u + 8 * (u in closed) for u in reversed(bits))
            self.assertEqual(dag.lookup(f, q, POLICY, 8).path, expected)
        self.assertEqual(compile_market(c, bits, rom_limit=len(f.wire)).wire, f.wire)
        with self.assertRaisesRegex(dag.Capacity, "ROM"):
            compile_market(c, bits, rom_limit=len(f.wire)-1)
        # Long common tail still costs real storage when every prefix differs.
        rows = list(chain(512).roads)
        for u in range(500, 508):
            rows[u] += ((u - 1, 2, u + 20),)
        with self.assertRaisesRegex(dag.Capacity, "ROM"):
            dag.compile_routes(tuple(rows), (507,), tuple(range(500, 508)), POLICY)

    def test_proof_detects_a_missing_reachable_label(self):
        edges = dag._graph(oracle.district().roads)
        labels, rows, _, _ = dag._solve(8, edges, 1, {})
        with self.assertRaisesRegex(ValueError, "unverified route label"):
            dag._prove(labels + [labels[-1]], rows, edges, 1, {})
        rows[1].clear()
        with self.assertRaisesRegex(ValueError, "better route"):
            dag._prove(labels, rows, edges, 1, {})

    def test_cook_budget_guards_are_independent_of_output_size(self):
        bits = tuple(range(1, 9))
        # 256 alternatives at node 8 amplify upstream work even when the
        # *requested* seller is adjacent. Decline before serving any subset.
        start = list(ladder().roads[:9])
        long = start + [((u-1, 1, u+20),) for u in range(9, 270)]
        dense = [*start[:-1], start[8] + tuple((8, 1, 100+e) for e in range(1030))]
        high = start + [tuple((8, 100, 100+e) for e in range(257))]
        for rows, error in ((long, "work"), (dense, "work"), (high, "frontier")):
            with self.assertRaisesRegex(dag.Capacity, error):
                dag.compile_routes(tuple(rows), (1,), bits, POLICY)

    def test_malformed_inputs_do_not_alias_valid_pins(self):
        c = oracle.district()
        f = compile_market(c, QUAY)
        for key in fields(POLICY):
            for v in (True, 0, 1.0, dag.U64 + 1):
                with self.assertRaises(ValueError):
                    replace(POLICY, **{key.name: v})
        for roads in (list(c.roads), ([],), (((0, 0, 1), (0, 1, 1)),),
                      (((0, -1, 0),),), (((0, 1 << 32, 0),),), (((0, 0, 16384),),)):
            with self.assertRaises(ValueError):
                dag.compile_routes(roads, (0,), (), POLICY)
        for bits in ((1, 1), (True,), (2,), tuple(range(9))):
            with self.assertRaises(ValueError):
                compile_market(c, bits)
        alias = (*c.roads[:2], ((0, True, 1),), *c.roads[3:])
        for q in (c._replace(closed=frozenset((True,))), c._replace(roads=alias),
                  c._replace(dusk=False), c._replace(sellers=(oracle.Seller(1, True),)),
                  c._replace(sellers=c.sellers[:1] * 2)):
            with self.assertRaises(ValueError):
                dag.rank(f, q, POLICY)


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        report()
    else:
        unittest.main()
