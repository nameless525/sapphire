"""The private batch helper must behave like independent Luau edit parses."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import unittest

if __package__:
    from . import luau_check, m7_api, m7_edit, m7_needs
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check
    import m7_api
    import m7_edit
    import m7_needs


def packet(sources):
    return bytes([len(sources)]) + b"".join(len(src).to_bytes(4, "big") + src for src in sources)


class EditFrames(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if os.name != "posix" or not shutil.which(os.environ.get("CXX", "c++")):
            raise unittest.SkipTest("Luau preview needs a POSIX C++17 compiler")
        try:
            luau_check.luau_source()
        except RuntimeError as error:
            raise unittest.SkipTest(str(error))
        cls.binary = m7_needs.parser_binary()

    def invoke(self, data, mode="--batch-edit"):
        result = subprocess.run([self.binary, mode], input=data, capture_output=True, timeout=5)
        return result.returncode, result.stdout, result.stderr

    def test_independent_trees_in_order_including_byte_spans_and_shadowing(self):
        call = r'World.flag(--[[é]] "ward_\x61nswer")'.encode()
        sources = [call, b"local World = {}\n" + call, call, b""]
        sources.extend(m7_api.starter(name).encode() for name in m7_api.RUNTIME_STARTERS)
        for start in range(0, len(sources), m7_edit.GROUP_LIMIT):
            group = sources[start:start + m7_edit.GROUP_LIMIT]
            expected = []
            for source in group:
                code, line, error = self.invoke(source, "--edit")
                self.assertEqual((code, error, line.count(b"\n")), (0, b"", 1))
                expected.append(line)
            self.assertEqual(self.invoke(packet(group)), (0, b"".join(expected), b""))

    def test_preview_is_not_edit_mode_and_dense_output_falls_back(self):
        sources = [b"local value: any = 2\nf(value)", b"if a then f(b) end"]
        self.assertEqual(self.invoke(packet(sources), "--batch-preview"),
                         (0, b"".join(self.invoke(s, "")[1] for s in sources), b""))
        self.assertEqual(self.invoke(packet(sources))[0], 1)
        for mode in ("--batch-preview", "--batch-edit"):
            source = b"local x={" + b"1," * 4000 + b"}"
            code, out, _ = self.invoke(source, "--edit" if mode == "--batch-edit" else "")
            self.assertEqual(code, 0)
            self.assertGreater(len(out), m7_edit.LIMIT)
            self.assertEqual(self.invoke(packet([b"a()", source]), mode), (2, b"", b""))

    def test_rejection_discards_prior_trees_and_partial_visitor_output(self):
        for bad in (b"local x =", b"local x: any = 1", b"f()\n" + b"x" * 97 + b"()"):
            with self.subTest(bad=bad):
                code, _, error = self.invoke(bad, "--edit")
                self.assertEqual(code, 1)
                self.assertTrue(error)
                self.assertEqual(self.invoke(packet([b"ok()", bad, b"later()"])), (1, b"", error))

    def test_exact_limits_truncation_and_trailing_bytes(self):
        full = b"--" + "é".encode() * (m7_edit.LIMIT // 2 - 1)
        count = m7_edit.GROUP_LIMIT
        self.assertEqual(self.invoke(packet([full] * count)), (0, b'["root",1,1,""]\n' * count, b""))
        good = packet([b"ok()", b"f()"])
        for bad in (b"", packet([]), packet([b""] * (count + 1)), packet([full + b"x"]),
                    b"\x01\xff\xff\xff\xff", good[:-4], good[:-1], good + b"\0"):
            with self.subTest(length=len(bad), prefix=bad[:5]):
                self.assertEqual(self.invoke(bad), (2, b"", b""))


if __name__ == "__main__":
    unittest.main()
