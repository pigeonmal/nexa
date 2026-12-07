#!/usr/bin/env python3
"""Write portable SHA-256 sidecars for release assets."""

import hashlib
import sys
from pathlib import Path

for name in sys.argv[1:]:
    asset = Path(name)
    digest = hashlib.sha256(asset.read_bytes()).hexdigest()
    asset.with_name(asset.name + ".sha256").write_text(f"{digest}  {asset.name}\n")
