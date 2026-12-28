"""Exact rest-pose mass vectors for A13 → I2. Synthetic millimetres, kilograms."""
from fractions import Fraction as F
from itertools import product
from pathlib import Path
from typing import NamedTuple, Optional
import unittest


class V(NamedTuple):
    x: F
    y: F
    z: F

    def __add__(self, other):
        return V(*(a + b for a, b in zip(self, other)))

    def __sub__(self, other):
        return V(*(a - b for a, b in zip(self, other)))

    def __mul__(self, factor):
        return V(*(a * factor for a in self))


def mid(a, b):
    return (a + b) * F(1, 2)


class Body(NamedTuple):
    mass: F
    center: V
    parent: Optional[str]
    pivot: V


def moments(*bodies):
    return sum(b.mass for b in bodies), sum((b.center * b.mass for b in bodies), V(0, 0, 0))


SIDES = ("Left", "Right")
# Both leg segments are 400 mm, giving A13 size = 1. Arms are deliberately asymmetric.
REQUIRED = {
    "Hips": V(0, 870, 0), "Spine": V(0, 960, 0), "Head": V(5, 1480, 30),
    "LeftUpperLeg": V(-90, 850, 0), "LeftLowerLeg": V(-90, 450, 0), "LeftFoot": V(-90, 50, 0),
    "RightUpperLeg": V(90, 850, 0), "RightLowerLeg": V(90, 450, 0), "RightFoot": V(90, 50, 0),
    "LeftUpperArm": V(-180, 1300, 0), "LeftLowerArm": V(-480, 1290, 10), "LeftHand": V(-880, 1290, 10),
    "RightUpperArm": V(190, 1310, 20), "RightLowerArm": V(470, 1300, 0), "RightHand": V(746, 1260, 44),
}
OPTIONAL = {
    "Chest": V(0, 1150, 10), "UpperChest": V(0, 1240, 12), "Neck": V(2, 1390, 25),
    "LeftShoulder": V(-42, 1280, 10), "RightShoulder": V(47, 1280, 10),
    "LeftToes": V(-102, 40, 130), "RightToes": V(95, 35, 135),
}


def a13(p, overrides):
    """Model the A13 body centers, active bone names and mass overrides only."""
    if not REQUIRED.keys() <= p.keys():
        raise ValueError("missing required bone")
    chest = next((k for k in ("UpperChest", "Chest") if k in p), None)
    top = p.get("Neck", p["Head"])
    sockets = mid(p["LeftUpperLeg"], p["RightUpperLeg"])
    bodies = {}

    def add(name, mass, center, parent):
        bodies[name] = Body(F(overrides.get(name, mass)), center, parent, p[name])

    add("Hips", 9, mid(p["Hips"], sockets), None)
    add("Spine", 7 if chest else 19, mid(p["Spine"], p[chest] if chest else top), "Hips")
    if chest:
        add(chest, 12, mid(p[chest], top), "Spine")
    add("Head", 5, p["Head"] + V(0, 120, 0), chest or "Spine")
    for s in SIDES:
        e, w = p[s + "LowerArm"], p[s + "Hand"]
        add(s + "UpperArm", 2, mid(p[s + "UpperArm"], e), chest or "Spine")
        add(s + "LowerArm", "1.6", mid(e, e + (w - e) * F(5, 4)), s + "UpperArm")
    for s in SIDES:
        knee, ankle = p[s + "LowerLeg"], p[s + "Foot"]
        add(s + "UpperLeg", 7, mid(p[s + "UpperLeg"], knee), "Hips")
        add(s + "LowerLeg", "3.5", mid(knee, ankle), s + "UpperLeg")
        toe = s + "Toes"
        toward = (p[toe] - ankle) * F(13, 10) if toe in p else V(0, 0, 150)
        add(s + "Foot", 1, ankle + V(toward.x, 0, toward.z) * F(2, 5) - V(0, 30, 0), s + "LowerLeg")
    if overrides.keys() - bodies.keys() or any(b.mass <= 0 for b in bodies.values()):
        raise ValueError("invalid A13 override")
    return bodies


def split(p, source):
    """Produce a separate live tree, retaining the post-override A13 first moment per donor."""
    donor = next((k for k in ("UpperChest", "Chest") if k in p), "Spine")
    torso = source[donor]
    virtual = donor == "Spine"
    chest = mid(p["Spine"], p.get("Neck", p["Head"])) if virtual else torso.pivot
    neck = p.get("Neck", chest + (p["Head"] - chest) * F(3, 4))
    unit = torso.mass / (19 if virtual else 12)
    parts = {"Neck": Body(unit, mid(neck, p["Head"]), "Chest", neck)}
    if virtual:
        parts["Spine"] = Body(7 * unit, mid(p["Spine"], chest), "Hips", p["Spine"])
    across = mid(p["LeftUpperArm"], p["RightUpperArm"])
    for s in SIDES:
        pivot = p.get(s + "Shoulder", across)
        parts[s + "Clavicle"] = Body(unit, mid(pivot, p[s + "UpperArm"]), "Chest", pivot)
    residual = torso.center * torso.mass - moments(*parts.values())[1]
    live = {"Hips": source["Hips"], "Spine": parts.pop("Spine", source["Spine"]),
            "Chest": Body(9 * unit, residual * (1 / (9 * unit)), "Spine", chest),
            "Neck": parts["Neck"], "Head": source["Head"]._replace(parent="Neck")}
    for s in SIDES:
        upper, lower = s + "UpperArm", s + "LowerArm"
        e, w = p[lower], p[s + "Hand"]
        share = source[lower].mass / 5
        live[s + "Clavicle"] = parts[s + "Clavicle"]
        live[upper] = source[upper]._replace(parent=s + "Clavicle")
        live[lower] = Body(4 * share, mid(e, w), upper, e)
        live[s + "Hand"] = Body(share, e + (w - e) * F(9, 8), lower, w)
        for name in ("UpperLeg", "LowerLeg", "Foot"):
            live[s + name] = source[s + name]
    return live


def check_tree(p, live):
    """Check 18 edges and child rest pivots independently of mass and center arithmetic."""
    chains = [["Hips", "Spine", "Chest", "Neck", "Head"]]
    for s in SIDES:
        chains.append(["Chest", s + "Clavicle", s + "UpperArm", s + "LowerArm", s + "Hand"])
        chains.append(["Hips", s + "UpperLeg", s + "LowerLeg", s + "Foot"])
    parents = {"Hips": None}
    for chain in chains:
        parents.update(zip(chain[1:], chain))
    if live.keys() != parents.keys():
        raise ValueError("segment set")
    pivots = p.copy()
    pivots["Chest"] = p.get("UpperChest", p.get("Chest", mid(p["Spine"], p.get("Neck", p["Head"]))))
    pivots.setdefault("Neck", mid(p["Head"], mid(pivots["Chest"], p["Head"])))
    for s in SIDES:
        pivots[s + "Clavicle"] = p.get(s + "Shoulder", mid(p["LeftUpperArm"], p["RightUpperArm"]))
    seen = set()
    for k, b in live.items():
        if b.parent != parents[k] or (b.parent and b.parent not in seen):
            raise ValueError("parent")
        if b.pivot != pivots[k] or (b.parent and b.pivot == live[b.parent].pivot):
            raise ValueError("pivot")
        if b.mass <= 0 or (b.parent and not F(1, 25) <= b.mass / live[b.parent].mass <= 25):
            raise ValueError("mass ratio")
        seen.add(k)


class RigMasses(unittest.TestCase):
    def test_fixed_parent_bindings_and_terminal_write(self):
        directory = Path(__file__).resolve().parents[1] / "subsystems" / "01-character-and-physics"
        schema = next(directory.glob("m7-d1-*.md")).read_text(encoding="utf-8")
        segment = schema.split("pub struct Segment {", 1)[1].split("}", 1)[0]
        self.assertIn("pub binding: SegmentBinding", segment)
        self.assertNotIn("pub joint:", segment)
        self.assertIn("Joint { joint: u16, helpers: CheckedSpan }", schema)
        self.assertIn("FixedParent { translation: Vec3, rotation: Quat }", schema)

        # Exact quarter-turn transforms in an axial section. Preserve the raw
        # helper and terminal order even across two intervening fixed parents.
        def compose(a, b):
            return a[0] * b[0], a[1] + a[0] * b[1]

        def inverse(t):
            r = t[0].conjugate()
            return r, -r * t[1]

        identity = (1, 0)
        frames = [(1j, 5 + 3j), (-1, -2 + 7j)]
        for count in range(3):
            fixed = identity
            for frame in frames[:count]:
                fixed = compose(fixed, frame)
            helper, joint = (-1j, 3 + 11j), (1j, 4 - 5j)
            raw = compose(helper, joint)
            physical = compose(inverse(fixed), raw)
            self.assertEqual(compose(fixed, physical), raw)
            solved = compose(physical, (-1j, 0))
            write = compose(inverse(helper), compose(fixed, solved))
            self.assertEqual(write, compose(joint, (-1j, 0)))
            self.assertEqual(compose(helper, write), compose(fixed, solved))
            if count:
                self.assertNotEqual(compose(helper, write), solved)

        for flags in product((False, True), repeat=5):
            p = {**REQUIRED, **{k: OPTIONAL[k] for k, on in zip(OPTIONAL, flags) if on}}
            source = a13(p, {})
            live = split(p, source)
            terminals = {"Chest": "UpperChest" if "UpperChest" in p else "Chest",
                         **{s + "Clavicle": s + "Shoulder" for s in SIDES}}
            bindings = {k: terminals.get(k, k) for k in live}
            fixed = {k for k, raw in bindings.items() if raw not in p}
            self.assertLessEqual(fixed, {"Chest", "Neck", "LeftClavicle", "RightClavicle"})
            writes = [joint for k, joint in bindings.items() if k not in fixed]
            self.assertEqual(len(set(writes)), 19 - len(fixed))
            self.assertTrue(REQUIRED.keys() <= set(writes))
            self.assertEqual(moments(*live.values()), moments(*source.values()))
            if fixed:
                self.assertLess(sum(b.mass for k, b in live.items() if k not in fixed),
                                moments(*source.values())[0])

    def test_reference_moments(self):
        chest = {"Chest": OPTIONAL["Chest"]}
        for extra, override, total, moment in (
            ({}, {}, "63.2", V(F(-135, 2), 59114, 645)),
            (chest, {}, "63.2", V(-85, 59099, 635)),
            (chest, {"Chest": 20}, "71.2", V(-65, 69619, 795)),
            (OPTIONAL, {}, "63.2", V(F(-2666, 25), 59414, F(3209, 5))),
        ):
            p = {**REQUIRED, **extra}
            a = a13(p, override)
            live = split(p, a)
            self.assertEqual(moments(*a.values()), (F(total), moment))
            self.assertEqual(moments(*live.values()), (F(total), moment))
            self.assertEqual(live["Chest"].mass, 15 if override else 9)

    def test_optional_maps_and_post_override_conservation(self):
        for flags in product((False, True), repeat=len(OPTIONAL)):
            p = {**REQUIRED, **{k: OPTIONAL[k] for k, on in zip(OPTIONAL, flags) if on}}
            donor = "UpperChest" if "UpperChest" in p else "Chest" if "Chest" in p else "Spine"
            for overrides in ({}, {donor: 20, "LeftLowerArm": "2.25", "RightLowerArm": "1.35"}):
                with self.subTest(flags=flags, overrides=overrides):
                    a = a13(p, overrides)
                    legacy = tuple(a.items())
                    live = split(p, a)
                    self.assertEqual(tuple(a.items()), legacy)  # G1 keeps the original tree and order.
                    self.assertEqual(len(a), 13 if donor == "Spine" else 14)
                    self.assertEqual(len(live), 19)
                    check_tree(p, live)
                    self.assertEqual(moments(*live.values()), moments(*a.values()))
                    torso = ["Chest", "Neck", "LeftClavicle", "RightClavicle"]
                    shares = [9, 1, 1, 1]
                    if donor == "Spine":
                        torso.append("Spine")
                        shares.append(7)
                    else:
                        self.assertEqual(live["Spine"], a["Spine"])
                    self.assertEqual(moments(*(live[k] for k in torso)), moments(a[donor]))
                    self.assertEqual([live[k].mass for k in torso],
                                     [a[donor].mass * n / sum(shares) for n in shares])
                    for s in SIDES:
                        arm, hand = live[s + "LowerArm"], live[s + "Hand"]
                        self.assertEqual(moments(arm, hand), moments(a[s + "LowerArm"]))
                        self.assertEqual(arm.mass, 4 * hand.mass)
                        self.assertEqual(arm.center, mid(arm.pivot, hand.pivot))
                        self.assertEqual(hand.center - hand.pivot, (hand.pivot - arm.pivot) * F(1, 8))

    def test_bad_maps_overrides_and_pivots(self):
        for k in REQUIRED:
            with self.assertRaisesRegex(ValueError, "missing"):
                a13({name: x for name, x in REQUIRED.items() if name != k}, {})
        for p, change in ((REQUIRED, {"Chest": 20}), ({**REQUIRED, **OPTIONAL}, {"Chest": 20}),
                          (REQUIRED, {"LeftHand": 1}), (REQUIRED, {"Spine": 0})):
            with self.assertRaisesRegex(ValueError, "override"):
                a13(p, change)
        live = split(REQUIRED, a13(REQUIRED, {}))
        for field, value in (("parent", "Chest"), ("pivot", live["LeftHand"].center), ("mass", F(100))):
            broken = {**live, "LeftHand": live["LeftHand"]._replace(**{field: value})}
            with self.assertRaisesRegex(ValueError, field):
                check_tree(REQUIRED, broken)
        for p in ({**REQUIRED, "LeftHand": REQUIRED["LeftLowerArm"]},
                  {**REQUIRED, "Neck": REQUIRED["Head"]}):
            with self.assertRaisesRegex(ValueError, "pivot"):
                check_tree(p, split(p, a13(p, {})))
        with self.assertRaisesRegex(ValueError, "segment set"):
            check_tree(REQUIRED, {**live, "UpperChest": live["Chest"]})

    def test_two_link_stabilization(self):
        # Ideal ratios for the native split.cpp control, before rounding to floats.
        live = split(REQUIRED, a13(REQUIRED, {}))
        arm, hand = live["LeftLowerArm"], live["LeftHand"]
        target = arm.mass, hand.mass
        offsets = tuple(arm.pivot.x - b.center.x for b in (arm, hand))
        self.assertEqual(target, (F("1.28"), F("0.32")))
        self.assertEqual(offsets, (200, 450))
        ratio = min(F("1.2"), max(F("0.8"), hand.mass / arm.mass))
        parent = sum(target) / (1 + ratio)
        stock = parent, ratio * parent
        self.assertEqual(stock, (F(8, 9), F(32, 45)))
        restored = tuple(m * (t / m) for m, t in zip(stock, target))
        for masses, center in ((target, 250), (stock, F(2800, 9)), (restored, 250)):
            self.assertEqual(sum(masses), F("1.6"))
            self.assertEqual(sum(m * x for m, x in zip(masses, offsets)), center * sum(masses))


if __name__ == "__main__":
    unittest.main()
