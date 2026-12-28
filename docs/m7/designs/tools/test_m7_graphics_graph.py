"""D12/D17/D39 pruning regressions. --engine PATH also runs the M6 Plan::compile planner."""
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from .test_m7_mips import Pass, compile_passes
    from .test_m7_post import Center, Primary
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_mips import Pass, compile_passes
    from test_m7_post import Center, Primary


def tex(name):
    return ((name, 1, 0),)


IMAGE, OUT, GRID, STATE, PREV, BANK, ATLAS = map(
    tex, ("linear", "output", "grid", "state", "previous", "bank", "atlas"))
COPIES = ("texture_copy", "exposure", "sun", "moon")


def meter(forced, *, eye=True):
    grid = [Pass("grid", IMAGE, GRID)] if eye else []
    return (grid + [Pass("finish", IMAGE + PREV + (GRID if eye else ()), STATE)]
            + [Pass(name, STATE if i == 0 else (), side_effect=name in forced)
               for i, name in enumerate(COPIES)]
            + [Pass("grade", IMAGE, OUT)])


def portal(preserve):
    prior = ATLAS if preserve else ()
    return ([Pass("clear", store=ATLAS)]
            + [Pass(tile, store=ATLAS, load=prior, partial=prior) for tile in ("left", "right")]
            + [Pass("main", ATLAS, OUT)])


def strips(preserve, force, *, shared=False):
    # Each transport closure records texture -> staging -> bank in order.
    prior = BANK if preserve else ()
    steps = []
    if shared:
        steps.append(Pass("pack", store=tex("packed")))
    for i in range(10):
        source = tex("packed" if shared else f"packed{i}")
        if not shared:
            steps.append(Pass(f"pack{i}", store=source))
        steps.append(Pass(f"transport{i}", source, BANK, load=prior,
                          partial=prior, side_effect=force))
    return steps + [Pass("sample", BANK, OUT)]


def cases():
    # M6 treats *all* imports as initially valid and as roots. These are
    # declarations, including intentionally incomplete negative controls.
    for persistent in (False, True):
        for flag in (False, True):
            imports = IMAGE + PREV + OUT + (STATE if persistent else ())
            expected = (["grid", "finish"] if persistent or flag else [])
            if flag:
                expected += list(COPIES)
            yield f"state-{int(persistent)}-copies-{int(flag)}", meter(COPIES if flag else ()), \
                imports, expected + ["grade"]
    for preserve in (False, True):
        yield f"atlas-{int(preserve)}", portal(preserve), OUT, \
            (["clear", "left"] if preserve else []) + ["right", "main"]
    for preserve, force in ((False, False), (True, False), (False, True), (True, True)):
        steps = strips(preserve, force)
        expected = steps if preserve or force else steps[-3:]
        yield f"strips-{int(preserve)}-{int(force)}", steps, BANK + OUT, [p.name for p in expected]
    shared = strips(True, True, shared=True)
    yield "one-pack", shared, BANK + OUT, [p.name for p in shared]


class GraphRoots(unittest.TestCase):
    def test_m6_pass_order(self):
        for label, steps, imports, expected in cases():
            with self.subTest(label=label):
                self.assertEqual(compile_passes(steps, imports, initialized=imports), expected)

    def test_every_copy_is_independently_required(self):
        for eye in (False, True):
            for missing in (None,) + COPIES:
                steps = meter(set(COPIES) - {missing}, eye=eye)
                live = compile_passes(steps, OUT + STATE, initialized=IMAGE + PREV)
                self.assertEqual(live, [s.name for s in steps if s.name != missing])
                # A uniform destination is invisible to a texture-only graph.
                uniform = dict.fromkeys(COPIES[1:], -1)
                transfer = None
                for name in live:
                    if name == "texture_copy":
                        transfer = dict(zip(COPIES[1:], (48, 32, 36)))
                    elif name in uniform and transfer:
                        uniform[name] = transfer[name]
                self.assertEqual(tuple(uniform.values()) == (48, 32, 36), missing is None)

    def test_side_effect_without_source_read_loses_transient_state(self):
        steps = meter(COPIES)
        steps[2] = steps[2]._replace(sample=())
        self.assertEqual(compile_passes(steps, OUT, initialized=IMAGE + PREV),
                         [*COPIES, "grade"])

    def test_preserve_required_before_culling_and_no_sample_feedback(self):
        steps = portal(True)
        for tile in (1, 2):
            bad = steps.copy()
            bad[tile] = bad[tile]._replace(load=())
            with self.assertRaisesRegex(ValueError, "preserve"):
                compile_passes(bad, OUT)
        with self.assertRaisesRegex(ValueError, "uninitialized"):
            compile_passes(steps[1:], OUT)
        with self.assertRaisesRegex(ValueError, "feedback"):
            compile_passes([steps[0], steps[1]._replace(sample=ATLAS), *steps[2:]], OUT)
        # An explicit full clear can kill a dead tile chain.
        reset = Pass("reset", store=ATLAS)
        self.assertEqual(compile_passes(steps[:-1] + [reset, steps[-1]], OUT), ["reset", "main"])

    def test_partial_bank_retains_untouched_words_and_pack_lifetime(self):
        for shared in (False, True):
            steps = strips(True, True, shared=shared)
            with self.assertRaisesRegex(ValueError, "uninitialized"):
                compile_passes(steps, OUT + BANK)
            live = compile_passes(steps, OUT + BANK, initialized=BANK)
            self.assertEqual([s.name for s in steps], live)
            words = [-1] * 12
            for name in live:
                if name.startswith("transport"):
                    index = int(name[len("transport"):])
                    words[index+1] = index
            self.assertEqual(words, [-1, *range(10), -1])
            bad = steps.copy()
            bad[1] = bad[1]._replace(load=())  # side effect alone cannot certify preserved bytes
            with self.assertRaisesRegex(ValueError, "preserve"):
                compile_passes(bad, OUT + BANK, initialized=BANK)
            if shared:
                bad = steps[:2] + [Pass("discard", discard=tex("packed"))] + steps[2:]
                with self.assertRaisesRegex(ValueError, "uninitialized"):
                    compile_passes(bad, OUT + BANK, initialized=BANK)

    def test_probe_requires_six_complete_faces_from_one_live_epoch(self):
        # One submitted face per refresh. A fence retires the range even when
        # the owner rejected the job, but cannot fill missing strip receipts.
        def ready(epoch, submissions, completed):
            done = {(face, name) for stamp, face, owner, steps in submissions
                    if stamp <= completed and owner == epoch
                    for name in compile_passes(steps, OUT + BANK, initialized=BANK)
                    if name.startswith("transport")}
            return done == {(face, f"transport{i}") for face in range(6) for i in range(10)}

        epoch = (1, 7, 15)  # device, probe assignment, refresh sequence
        batch = [(i+1, i, epoch, strips(True, True, shared=True)) for i in range(6)]
        self.assertFalse(ready(epoch, batch, 5))
        self.assertTrue(ready(epoch, batch, 6))
        self.assertFalse(ready((1, 7, 16), batch, 6))
        batch[1][-1].pop(4)  # cancellation leaves face one incomplete
        self.assertFalse(ready(epoch, batch + [batch[0]], 6))
        self.assertFalse(ready(epoch, batch + [(7, 1, (1, 6, 15), strips(True, True))], 7))

    def test_history_is_an_independent_export_and_requires_a_matching_owner(self):
        clean, depth = tex("clean"), tex("depth")
        steps = [Pass("resolve", PREV + IMAGE, clean), Pass("depth", IMAGE, depth),
                 Pass("publish", clean, STATE), Pass("sharp", clean, OUT)]
        self.assertEqual(compile_passes(steps, OUT, initialized=IMAGE + PREV), ["resolve", "sharp"])
        exports = STATE + depth + OUT
        self.assertEqual(compile_passes(steps, exports, initialized=IMAGE + PREV),
                         ["resolve", "depth", "publish", "sharp"])
        for stale in ((), (("previous", 2, 0),)):
            with self.assertRaisesRegex(ValueError, "uninitialized"):
                compile_passes(steps, exports, initialized=IMAGE + stale)
        # A compiled output and a completed queue still need a shown receipt.
        view = Primary(Center((1, 1, "game", 1), 0, 0., 1., 0., None))
        old = view.accepted
        key = (1, 1, "game", 2)
        view.select_and_present(key, 8, .1, None)
        self.assertIs(view.accepted, old)
        retry = (2, 1, "game", 3)
        self.assertIsNone(view.select_and_present(retry, 9, .2, None))
        self.assertFalse(view.receipt(key, "shown"))
        self.assertIs(view.accepted, old)
        self.assertTrue(view.receipt(retry, "shown"))
        self.assertEqual(view.accepted.key, retry)

    def test_native_structural_check_rejects_missing_symbols(self):
        # RT-18: native() validates structural Plan::compile symbols instead of a brittle single SHA.
        with TemporaryDirectory() as tmp:
            plan_path = Path(tmp) / "crates/sapphire_render/src/graph/plan.rs"
            plan_path.parent.mkdir(parents=True)
            plan_path.write_text("pub struct Plan {}\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "missing required Plan::compile"):
                native(tmp)


_REQUIRED_PLAN_SYMBOLS = (
    "pub struct Plan",
    "pub struct Shape",
    "pub fn compile",
    "add_texture",
    "add_pass",
    "add_access",
    "slot_descs",
)


def native(engine):
    """Run the CPU-only Plan::compile from an engine checkout with opaque descriptor identities."""
    planner_src = (Path(engine) / "crates/sapphire_render/src/graph/plan.rs").read_text(encoding="utf-8")
    missing = [sym for sym in _REQUIRED_PLAN_SYMBOLS if sym not in planner_src]
    if missing:
        raise ValueError(f"missing required Plan::compile symbols in plan.rs: {', '.join(missing)}")
    planner = planner_src.split("#[cfg(test)]")[0].replace(
        "use sapphire_rhi::TransientDesc;", "use super::TransientDesc;").replace(
        'profiling::scope!("Plan::compile");', '')
    code = ["""
#![allow(dead_code)]
mod plan;
#[derive(Debug,PartialEq,Eq,Copy,Clone)] struct TransientDesc(&'static str);
#[derive(Debug,PartialEq,Eq,Copy,Clone)] struct TextureId(u32);
impl TextureId { fn index(self) -> usize { self.0 as usize } }
#[derive(Debug)] enum GraphError { ReadBeforeWrite { pass: &'static str, texture: &'static str } }
fn main() {
    let mut plan = plan::Plan::default();
"""]
    for label, steps, imports, expected in cases():
        live = compile_passes(steps, imports, initialized=imports)
        if live != expected:
            raise AssertionError(label)
        code.append("let mut g = plan::Shape::default();")
        textures = sorted({ref for step in steps for ref in step.sample + step.store + step.load})
        for ref in textures:
            name = ref[0]
            # Same descriptor for every RF1 strip, distinct logical texture IDs.
            desc = "None" if ref in imports else f'Some(TransientDesc("{name.rstrip("0123456789")}"))'
            code.append(f'let {name} = g.add_texture("{name}", (1,1), {desc});')
        for step in steps:
            code.append(f'let _p = g.add_pass("{step.name}");')
            for ref in step.sample + step.load:
                code.append(f"g.add_access(_p, {ref[0]}, false);")
            for ref in step.store:
                code.append(f"g.add_access(_p, {ref[0]}, true);")
            if step.side_effect:
                code.append("g.passes[_p].side_effect = true;")
        indices = [i for i, step in enumerate(steps) if step.name in live]
        code.append("plan.compile(&g).unwrap();")
        code.append(f'assert_eq!(plan.passes, {indices}, "{label}");')
        if label.startswith("strips"):
            code.append("assert_eq!(plan.slot_descs.len(), 1);")
        code.append(f'println!("{label} {{:?}}", plan.passes);')
    code.append("}")
    with TemporaryDirectory() as tmp:
        folder = Path(tmp)
        (folder / "plan.rs").write_text(planner, encoding="utf-8")
        (folder / "main.rs").write_text("\n".join(code), encoding="utf-8")
        subprocess.run(["rustc", "--edition", "2024", "main.rs", "-o", "check"], cwd=tmp, check=True)
        subprocess.run([folder / "check"], cwd=tmp, check=True)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--engine":
        native(sys.argv[2])
    else:
        unittest.main()
