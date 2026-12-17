"""Compile the owned probe against a verified API snapshot; never start Paper."""

import argparse
from pathlib import Path
import os
import sys
import subprocess
import tempfile
import zipfile

from importlib.machinery import SourceFileLoader
from types import ModuleType


HERE = Path(__file__).resolve().parent
FIXTURE = HERE / "paper-native-fixture"
STEM = "org/morecore/fixture/paper/NativePaperLifecycleProbe"


def build(root, pins, jdk, output):
    sys.dont_write_bytecode = True
    verifier = ModuleType("paper_runtime_artifacts")
    SourceFileLoader(verifier.__name__, str(HERE / "check-paper-runtime-artifacts.py")).exec_module(verifier)
    javac = (jdk / "bin/javac").resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="morecore-paper-probe-") as work:
        work = Path(work)
        api = work / "api.jar"
        with api.open("xb") as snapshot:
            verifier.verify(root, pins, api_snapshot=snapshot)
        # javac can follow a class-path reference to another archive. Refuse
        # any manifest that declares one; only the pinned API is supplied.
        with zipfile.ZipFile(api) as archive:
            names = set()
            for info in archive.infolist():
                # Even a repinned input must present one unambiguous entry to
                # javac; the role verifier only checks its fixed marker names.
                if info.filename in names:
                    raise ValueError(f"API contains duplicate compiler entry: {info.filename}")
                names.add(info.filename)
                # A multi-release archive can substitute a class for the
                # base entry checked by the role verifier. This offline probe
                # deliberately accepts only a single base class view.
                if info.filename.startswith("META-INF/versions/") and info.filename.endswith(".class"):
                    raise ValueError(f"API contains a versioned compiler class: {info.filename}")
                if info.filename.upper() == "META-INF/MANIFEST.MF":
                    if info.file_size > 64 * 1024:
                        raise ValueError("API manifest exceeds the compiler input budget")
                    manifest = archive.read(info).replace(b"\r\n", b"\n").replace(b"\r", b"\n")
                    headers = manifest.replace(b"\n ", b"").splitlines()
                    if any(line.lower().startswith(b"class-path:") for line in headers):
                        raise ValueError("API manifest has an external compiler class path")
                elif info.filename.upper() == "META-INF/INDEX.LIST":
                    raise ValueError("API has an external compiler archive index")
        classes = work / "classes"
        classes.mkdir()
        empty = work / "empty"
        empty.mkdir()
        # Do not let inherited Java launcher options, annotation processors,
        # implicit sources or the working directory augment the class path.
        subprocess.run(
            [str(javac), "-proc:none", "-implicit:none", "-sourcepath", str(empty),
             "-classpath", str(api), "-d", str(classes),
             str(FIXTURE / "NativePaperLifecycleProbe.java")],
            cwd=work, env={"PATH": "/usr/bin:/bin", "HOME": str(work), "LANG": "C"},
            stdin=subprocess.DEVNULL, check=True, timeout=30,
        )
        expected = {STEM + ".class", STEM + "$Phase.class"}
        found = {str(f.relative_to(classes)) for f in classes.rglob("*") if f.is_file()}
        if found != expected:
            raise ValueError("compiler did not emit exactly the owned probe classes")
        publish_probe(output, classes, expected)


def publish_probe(output, classes, expected):
    # This is one repository-owned descriptor, not a general YAML parser.
    # Validate exactly the four fixed fields and publish those same bytes.
    descriptor = (FIXTURE / "plugin.yml").read_bytes()
    declared = descriptor.decode("utf-8").splitlines()
    required = {
        "name: MoreCoreNativePaperProbe",
        "version: '1.0'",
        f"main: {STEM.replace('/', '.')}",
        "api-version: '1.21.11'",
    }
    if len(declared) != len(required) or set(declared) != required:
        raise ValueError("owned probe descriptor does not match the fixed lifecycle entrypoint")
    # Stage beside the final path, then publish the complete archive without
    # ever replacing an existing entry or exposing a partial JAR.
    with tempfile.TemporaryDirectory(prefix=".morecore-paper-probe-", dir=output.parent) as tmp:
        staged = Path(tmp) / "probe.jar"
        # Keep host timestamps, permissions and zlib out of the package.
        with zipfile.ZipFile(staged, "x") as archive:
            for name in sorted(expected | {"plugin.yml"}):
                data = descriptor if name == "plugin.yml" else (classes / name).read_bytes()
                entry = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
                entry.create_system = 3  # Unix file mode, independent of host.
                entry.external_attr = 0o100644 << 16
                archive.writestr(entry, data)
        os.link(staged, output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("artifact_root", "pin_manifest", "jdk", "output"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    try:
        build(args.artifact_root, args.pin_manifest, args.jdk, args.output)
    except (OSError, ValueError, UnicodeError, zipfile.BadZipFile, RuntimeError,
            subprocess.SubprocessError) as error:
        parser.exit(1, f"Native Paper probe compilation refused: {error}\n")
    print("Owned probe packaged against the pinned API. Paper was not started.")


if __name__ == "__main__":
    main()
