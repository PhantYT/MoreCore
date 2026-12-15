#!/usr/bin/env python3
"""Read-only CLI smoke. Pass the built MoreCore executable as argv[1]."""
from pathlib import Path
import subprocess
import sys
import tempfile

exe = Path(sys.argv[1]).resolve(strict=True)
with tempfile.TemporaryDirectory(prefix="morecore-fortress-plan-") as root:
    cwd = Path(root)

    def invoke(*args):
        return subprocess.run(
            [exe, "nether-fortress-plan", *args],
            cwd=cwd,
            capture_output=True,
            text=True,
            timeout=10,
            check=False,
        )

    good = invoke("0", "15", "2")
    assert good.returncode == 0 and not good.stderr, good
    assert invoke("0", "15", "2").stdout == good.stdout
    lines = good.stdout.splitlines()
    assert "scope\tgeometry-only; admission-not-checked" in lines
    assert "piece-count\t129" in lines
    assert "bounds\t157\t48\t26\t356\t81\t154" in lines
    assert len(lines) == 8 + 129

    for args, expected in [
        (("0", "-27", "-10"), "starts with Bastion"),
        (("0", "0", "0"), "spacing candidate"),
        (("0", "2147483647", "0"), "diagnostic range"),
        (("0", "15", "2", "extra"), "Usage:"),
    ]:
        refused = invoke(*args)
        assert refused.returncode != 0 and not refused.stdout, refused
        assert expected in refused.stderr, refused

    assert not list(cwd.iterdir()), "read-only diagnostic created files"
print("Fortress geometry CLI: deterministic, fail-closed, and no files written")
