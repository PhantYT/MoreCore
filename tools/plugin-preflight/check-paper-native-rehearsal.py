"""Reject unverified inputs; this prelaunch check never compiles or starts Paper."""

import argparse
import importlib.util
from pathlib import Path
import sys
import zipfile


HERE = Path(__file__).parent
ARTIFACT_TOOL = HERE / "check-paper-runtime-artifacts.py"


def artifact_verifier():
    spec = importlib.util.spec_from_file_location("paper_runtime_artifacts", ARTIFACT_TOOL)
    if spec is None or spec.loader is None:
        raise ValueError("the repository artifact verifier is unavailable")
    verifier = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(verifier)
    return verifier


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("artifact_root", type=Path)
    parser.add_argument("pin_manifest", type=Path)
    args = parser.parse_args()
    # Do not generate __pycache__ in a source checkout as a side effect of the gate.
    sys.dont_write_bytecode = True
    try:
        build, count = artifact_verifier().verify(args.artifact_root, args.pin_manifest)
    except (OSError, ValueError, UnicodeError, zipfile.BadZipFile, RuntimeError) as error:
        parser.exit(1, f"Native Paper rehearsal blocked before launch: {error}\n")
    # Asset matching is not a network sandbox. Deliberately do not launch
    # a JVM, compile, stage a server/EULA, or accept an override switch.
    parser.exit(
        2,
        f"Build {build}: {count} local pins matched; compilation and native launch were not run.\n"
        "An independently network-isolated owned environment is required for manual rehearsal.\n",
    )


if __name__ == "__main__":
    main()
