"""Exercise the offline hosts directly, independently of edit-time checks."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import unittest

if __package__:
    from . import luau_check, m7_api
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api


class VMContracts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Offline Luau needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            raise unittest.SkipTest(str(error))
        cls.runner = luau_check.build()

    def check_vm(self, name, author, error=None, *, probe=""):
        source = m7_api.assemble(name, author=author) + probe
        run = subprocess.run([self.runner, "pilot", name + ".luau"], input=source,
                             capture_output=True, text=True, timeout=30)
        self.assertEqual(run.returncode, 1 if error else 0, run.stderr)
        if error:
            self.assertTrue(run.stderr.rstrip().endswith(": " + error), run.stderr)
        else:
            self.assertEqual(run.stdout, {"surge": "pilot surge\t16\n", "witness": "pilot witnesses\t8\n"}[name])

    def test_save_state_installation(self):
        for name, key, field, default in (("surge", "rift_surge", "charges", "0"),
                                           ("witness", "witness", "fact", "nil :: FactId?")):
            source = m7_api.starter(name)
            declaration = f'local state = Save.state("{key}", {{ {field} = {default} }})'
            self.assertEqual(source.count(declaration), 1)
            copy = declaration.replace("local state", "local _copy")
            once = f"declare {key} once during installation"
            cases = [
                (source, None),
                (source.replace(declaration, f"local state = {{ {field} = {default} }}"),
                 f"missing {key} declaration at installation"),
                (source + "\n" + copy, once),
                (source.replace(":run(function(ev)", ":run(function(ev)\n" + copy), once),
                (source + f"\nlocal _value = state.{field}", f"{key} read during installation"),
                (source + f"\nstate.{field} = {default}",
                 "rift_surge write outside action" if name == "surge" else "witness write during installation"),
            ]
            for author, error in cases:
                with self.subTest(name=name, author=author):
                    self.check_vm(name, author, error)

    def test_surge_reserves_before_handler_even_for_empty_query(self):
        self.check_vm("surge", m7_api.starter("surge"), probe="""
-- The Philox run ends with 32 records and insufficient draw quota.
-- Isolate command admission by restoring just the quota.
quota = 1000
local original = handler
handler = function() error("entered an unreserved handler") end
for used = 32, 17, -1 do
    assert(deliver(origin, reaction) == "cmd_ring_full")
    assert(deliver(vector.zero, reaction) == "cmd_ring_full")
    assert(#journal == used and queries == 3 and attempts == 48)
    assert(cursor == 16 and work == 24 and board.charges == 16)
    table.remove(journal)
end
-- An empty query releases all 16 reserved records for the next delivery.
handler = original
assert(deliver(vector.zero, reaction) == "committed" and #journal == 16)
assert(deliver(origin, reaction) == "committed" and #journal == 32)
assert(queries == 5 and attempts == 64 and board.charges == 24)
""")

    def test_surge_rejects_undeclared_work_and_transient_writes(self):
        source = m7_api.starter("surge")
        self.check_vm("surge", source.replace(":atomic()", ":where(function() state.charges = 0 "
                                              "return true end):atomic()"), "rift_surge write outside action")
        for body, error in (
            ('local _s = Rng.fork("rift_surge_arc")', "bind surge stream during installation"),
            ('for _ = 1, 9 do Rng.int(stream, 0, 6) end', "surge exceeded reserved draws"),
            ('for _ = 1, 17 do Fields.apply_gauge(ev.caster, "arcane", 1) end', "surge exceeded reserved commands"),
            ('state.charges = math.huge', "invalid surge write"),
            ('state.charges = 0 / 0', "invalid surge write"),
        ):
            with self.subTest(body=body):
                self.check_vm("surge", source.replace(":run(function(ev)", ":run(function(ev)\n" + body), error)


if __name__ == "__main__":
    unittest.main()
