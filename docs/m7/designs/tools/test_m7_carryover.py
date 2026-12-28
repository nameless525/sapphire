"""Hold the register of what M6 left to M7: every row has an owner the plan knows."""
from contextlib import redirect_stdout
from functools import partial
from io import StringIO
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

if __package__:
    from . import m7_carryover as carry
else:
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
        self.assertEqual(len(register), carry.ROWS)
        self.assertEqual(carry.audit(register, packages), [])
        self.assertEqual(carry.first_table(register), [])

    def test_a_register_that_lost_or_misnamed_a_row_is_refused(self):
        text = carry.REGISTER.read_text(encoding="utf-8")
        lines = text.splitlines(keepends=True)
        header = "| " + " | ".join(carry.COLUMNS) + " |"
        last = text.rindex(header)
        end = next(n for n, line in enumerate(lines) if "</a>C160 |" in line)
        # Any open row will do, so that closing one or giving it another owner never breaks this test.
        item = next(row for row in carry.rows() if carry.OWNER.match(row["M7 owner"]) and not carry.closed(row))
        name = carry.ROW_ID.fullmatch(item["ID"])[2]
        rule = next(n for n, line in enumerate(lines) if line.startswith("| Row | Why it comes first |")) + 1
        listed = f"| [{name}](#{name.lower()}) | Why. | {{}} |\n"
        own = next(n for n, line in enumerate(lines) if f"</a>{name} |" in line)
        broken = {
            "a renamed header": text[:last] + header.replace("Adds", "Size") + text[last + len(header):],
            "a lost table": text[:last],
            "a lost row": "".join(lines[:end] + lines[end + 1:]),
            "another owner in the first table": "".join(
                lines[:rule + 1] + [listed.format("Nobody")] + lines[rule + 1:]),
            "a closed row in the first table": "".join(
                lines[:rule + 1] + [listed.format(item["M7 owner"])] + lines[rule + 1:own]
                + [lines[own].replace(f"</a>{name} | ", f"</a>{name} | Closed in #900. ")] + lines[own + 1:]),
            "no first table": text.replace("| Why it comes first |", "| Why |"),
        }
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / carry.REGISTER.name
            for name, changed in {"the register": text, **broken}.items():
                path.write_text(changed, encoding="utf-8")
                with self.subTest(name), mock.patch.object(carry, "REGISTER", path), \
                        mock.patch.object(carry, "rows", partial(carry.rows, path)), \
                        mock.patch.object(carry, "first_table", partial(carry.first_table, path=path)), \
                        redirect_stdout(StringIO()):
                    if name == "the register":
                        carry.main([])
                    else:
                        self.assertNotEqual(changed, text)
                        self.assertRaises(SystemExit, carry.main, [])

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
        rows.append(row("C003", item="**Closed in #900: done.**"))
        self.assertEqual(carry.summary(rows), ({"D": 1, "Maintainer": 1}, 3.0))


if __name__ == "__main__":
    unittest.main()
