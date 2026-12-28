#!/usr/bin/env python3
"""Compatibility entry point. The release plan uses designs/tools/m7_qualification_bookings.py."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from m7_qualification_bookings import *


if __name__ == "__main__":
    main()
