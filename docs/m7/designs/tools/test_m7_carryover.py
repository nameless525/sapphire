"""Hold the register of what M6 left to M7: every row has an owner the plan knows."""
import json
import unittest

if __package__:
    from . import m7_carryover as carry
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_carryover as carry


def row(name="C001", item="Something", source="[m6-plan](../../m6-plan.md)", owner="[D0](m7-plan.md#pkg-d0)", size="S"):
    return dict(zip(carry.COLUMNS, (f'<a id="{name.lower()}"></a>{name}', item, source, owner, size)))


class Register(unittest.TestCase):
    def test_every_item_m6_left_has_an_owner(self):
        packages = json.loads(carry.MANIFEST.read_text(encoding="utf-8"))["packages"]
        register = carry.rows()
        self.assertGreater(len(register), 40)
        self.assertEqual(carry.audit(register, packages), [])

    def test_a_row_without_a_home_is_refused(self):
        packages = {"D0": {}, "D1": {}}
        two = "[D0](m7-plan.md#pkg-d0), [D1](m7-plan.md#pkg-d1)"
        for fine in (row(), row(owner=two), row(owner=two, size="—")):
            self.assertEqual(carry.audit([fine], packages), [], fine)
        for owner in ("Maintainer · with a phone", "Not in M7: superseded"):
            self.assertEqual(carry.audit([row(owner=owner, size="—")], packages), [], owner)
        for bad in (row(owner=""), row(owner="—"), row(owner="Not in M7"), row(owner="Not in M7: "), row(owner="D0"),
                    row(owner="Maintainer"), row(owner="Maintainer · "), row(owner="Maintainer · a phone"),
                    row(owner="[D99](m7-plan.md#pkg-d99)"), row(owner="[D0](m7-plan.md#pkg-d1)"),
                    row(owner="[D0](m7-plan.md#pkg-d0), [D99](m7-plan.md#pkg-d99)"),
                    row(owner="[D0](m7-plan.md#pkg-d0), [D1](m7-plan.md#pkg-d0)"),
                    row(owner="[D0](m7-plan.md#pkg-d0) and later"),
                    row(size=""), row(size="big"), row(item=""), row(source=""), row(source="m6-plan")):
            self.assertTrue(carry.audit([bad], packages), bad)

    def test_ids_are_single_and_in_order(self):
        packages = {"D0": {}}
        self.assertTrue(carry.audit([row("C001"), row("C001")], packages))
        self.assertTrue(carry.audit([row("C002"), row("C001")], packages))
        self.assertTrue(carry.audit([row("C001"), row("C003")], packages))
        self.assertEqual(carry.audit([row("C001"), row("C002")], packages), [])

    def test_days_count_for_the_first_owner(self):
        rows = [row(owner="[D0](m7-plan.md#pkg-d0), [BI3](m7-plan.md#pkg-bi3)", size="M"),
                row("C002", owner="Maintainer · a phone", size="—")]
        self.assertEqual(carry.summary(rows), ({"D": 1, "Maintainer": 1}, 3.0))


if __name__ == "__main__":
    unittest.main()
