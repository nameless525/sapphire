"""Borrowed reset keeps the original failing witnesses and reruns with larger tables."""
from hashlib import sha256
from pathlib import Path
import re
import subprocess

HERE = Path(__file__).resolve().parent
SUITE = "ccb1e7a7c7738000b5b6d86ad7914bd2cb4464297ba0df2a3c4a7d2fbe489d1a"
BOUNDARIES = "4b1a06016f1677a9a3107400f793b69fd656444413c89bd04e6ee070322911a1"
FAILURES = {
    "custom_argument_allocations_are_host_work_while_lua_allocations_remain_vm_work":
        (462, "the nested and outer Lua tables allocate in the VM"),
    "nested_host_and_vm_entries_restore_allocation_attribution":
        (190, "the hook allocated in the VM"),
}


def expected():
    data = (HERE / "controls.txt").read_bytes()
    if sha256(data).hexdigest() != SUITE:
        raise ValueError("borrowed control capture mismatch")
    return [line.split() for line in data.decode("ascii").splitlines()[1:]]


def validate(status, text, expect_failures):
    rows = re.findall(r"^test (\S+) \.\.\. (ok|FAILED)$", text, re.M)
    want = [(name, first if expect_failures else second) for first, second, name in expected()]
    if rows != want or status != (101 if expect_failures else 0):
        raise ValueError(f"unexpected script results (expected failures={expect_failures}, exit={status})")
    if expect_failures:
        for name, (line, message) in FAILURES.items():
            if not re.search(rf"thread '{name}' \(\d+\) panicked at "
                             rf"crates/sapphire_script/tests/boundaries.rs:{line}:5:\n{message}$", text, re.M):
                raise ValueError(f"unexpected failure in {name}")


def run(tree, env):
    test = tree / "crates/sapphire_script/tests/boundaries.rs"
    data = test.read_bytes()
    old = b"local t = {} for i = 1, 32"
    if sha256(data).hexdigest() != BOUNDARIES or data.count(old) != 3:
        raise ValueError("unexpected allocation controls")
    for reserved in (False, True):
        if reserved:
            test.write_bytes(data.replace(old, b"local t = table.create(128) for i = 1, 32"))
        result = subprocess.run(
            ["cargo", "+1.99.0", "test", "--frozen", "--no-fail-fast", "-j", "3", "-p",
             "sapphire_script", "--lib", "--tests", "--", "--test-threads=1"],
            cwd=tree, env=env, capture_output=True, encoding="utf-8")
        try:
            validate(result.returncode, result.stdout, env["M7_VARIANT"] == "borrowed" and not reserved)
        except ValueError as error:
            raise ValueError(f"{error}\n{result.stderr[-1000:]}") from error
