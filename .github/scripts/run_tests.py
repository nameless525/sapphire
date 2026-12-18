#!/usr/bin/env python3
"""Run the complete CI script test suite with its local Python prerequisite checked first."""

from pathlib import Path
import sys
import unittest


if __name__ == "__main__":
    if sys.version_info < (3, 11):
        sys.exit(f"CI script tests require Python 3.11 or newer (running {sys.version.split()[0]}).")
    unittest.main(
        module=None,
        argv=[sys.argv[0], "discover", "-s", str(Path(__file__).parent), "-p", "test_*.py", *sys.argv[1:]],
    )
