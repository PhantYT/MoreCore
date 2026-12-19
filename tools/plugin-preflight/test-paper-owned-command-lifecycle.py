"""Run an owned JDK 21 Paper lifecycle fixture with a pinned API, not a server or plugin."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

PAPER_SHA256 = "c577b181c11a8674310e56c92a91e31c010b7f04c9bd10b91c3be18374401070"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jdk", type=Path)
    parser.add_argument("paper_api", type=Path)
    args = parser.parse_args()
    api = args.paper_api.resolve(strict=True)
    with api.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != PAPER_SHA256:
            parser.error("Paper API digest mismatch")
    bin_dir = args.jdk.resolve(strict=True) / "bin"
    fixture = Path(__file__).with_name("PaperOwnedCommandLifecycleFixture.java").resolve(strict=True)
    with TemporaryDirectory() as work:
        subprocess.run(
            [bin_dir / "javac", "-proc:none", "--release", "21", "-cp", api, "-d", work, fixture],
            check=True, timeout=30, cwd=work,
        )
        subprocess.run(
            [bin_dir / "java", "-cp", os.pathsep.join((work, str(api))), "PaperOwnedCommandLifecycleFixture"],
            check=True, timeout=30, cwd=work,
        )


if __name__ == "__main__":
    main()
