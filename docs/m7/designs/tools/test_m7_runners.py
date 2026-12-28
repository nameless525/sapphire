"""Offline Luau runner controls. Unit tests require no Cargo cache or compiler."""
from contextlib import redirect_stderr, redirect_stdout
import hashlib
from io import StringIO
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

if __package__:
    from . import luau_check as runner
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import luau_check as runner


class LuauRunnerTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()

    @unittest.skipUnless(os.name == "posix", "private POSIX cache")
    def test_digest_covers_paths_contents_and_symlinked_include_directories(self):
        tree = self.root / "registry/src/cache" / runner.CRATE / "luau"
        for part in runner.PARTS:
            (tree / part).mkdir(parents=True)
        source = tree / "VM/test.cpp"
        source.write_bytes(b"fixture")
        digest = hashlib.sha256(b"VM/test.cpp\0" + hashlib.sha256(b"fixture").digest()).hexdigest()
        with patch.dict(os.environ, CARGO_HOME=str(self.root)), patch.object(runner, "SOURCE_HASH", digest):
            self.assertEqual(runner.luau_source(), tree)
            source.write_bytes(b"changed")
            with self.assertRaises(RuntimeError):
                runner.luau_source()
            source.write_bytes(b"fixture")
            renamed = source.rename(tree / "Ast/test.cpp")
            with self.assertRaises(RuntimeError):
                runner.luau_source()
            renamed.rename(source)
            (tree / "VM/include").symlink_to(self.root, target_is_directory=True)
            with self.assertRaises(RuntimeError):
                runner.luau_source()

    @unittest.skipUnless(os.name == "posix", "private POSIX cache")
    def test_runner_rejects_symlink_writable_or_noop_executable(self):
        binary = self.root / "runner"
        binary.touch(mode=0o700)
        link = self.root / "link"
        link.symlink_to(binary)
        no_op = subprocess.CompletedProcess([], 0, b"", b"")
        with patch.object(subprocess, "run", return_value=no_op) as run:
            with self.assertRaises(RuntimeError):
                runner.verify_runner(link)
            binary.chmod(0o722)
            with self.assertRaises(RuntimeError):
                runner.verify_runner(binary)
            run.assert_not_called()
            binary.chmod(0o700)
            with self.assertRaisesRegex(RuntimeError, "run control"):
                runner.verify_runner(binary)

    def test_compile_only_rejects_nul_and_aggregates_failures(self):
        paths = [self.root / f"{name} script.luau" for name in ("nul", "fail", "slow", "ok")]
        for path, source in zip(paths, (b"return\0bad", b"??", b"slow", b"return")):
            path.write_bytes(source)
        results = [subprocess.CompletedProcess([], 1), subprocess.TimeoutExpired("runner", 30),
                   subprocess.CompletedProcess([], 0)]
        with patch.object(runner, "build", return_value=Path("runner")), \
             patch.object(subprocess, "run", side_effect=results) as run, \
             redirect_stdout(StringIO()) as out, redirect_stderr(StringIO()) as err:
            self.assertEqual(runner.main(["--compile-only", *map(str, paths)]), 1)
        self.assertIn("embedded NUL", err.getvalue())
        self.assertIn("timed out", err.getvalue())
        self.assertEqual(out.getvalue().strip(), f"OK compile {paths[-1]}")
        self.assertEqual(run.call_count, 3)
        for call, path in zip(run.call_args_list, paths[1:]):
            self.assertEqual(call.args[0], [Path("runner"), "compile", path])
            self.assertEqual(call.kwargs, {"input": path.read_bytes(), "timeout": 30})


if __name__ == "__main__":
    unittest.main()
