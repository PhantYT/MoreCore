"""Compile the owned probe against a verified API snapshot; never start Paper."""

import argparse
import hashlib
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


PAPER_133_SERVER = "2b1e11c038d4ea44d7932c3bbd00c41b120f7e5b7824dd008fdc4dd18e5e8db1"
PAPER_133_API = "c577b181c11a8674310e56c92a91e31c010b7f04c9bd10b91c3be18374401070"
PAPER_133_KEY = "eec172d63db77b40eb7abeeb25f65eedea89bd30264d057b68b12fecb731be5e"
PAPER_133_KEY_ENTRY = "META-INF/libraries/net/kyori/adventure-key/4.26.1/adventure-key-4.26.1.jar"


def verify_compiler_archive(path, label):
    # javac can follow references to other archives. Every explicit compiler
    # input is checked independently; annotation processing is also disabled.
    with zipfile.ZipFile(path) as archive:
        names = set()
        for info in archive.infolist():
            if info.filename in names:
                raise ValueError(f"{label} contains duplicate compiler entry: {info.filename}")
            names.add(info.filename)
            if info.filename.startswith("META-INF/versions/") and info.filename.endswith(".class"):
                raise ValueError(f"{label} contains a versioned compiler class: {info.filename}")
            if info.filename.upper() == "META-INF/MANIFEST.MF":
                if info.file_size > 64 * 1024:
                    raise ValueError(f"{label} manifest exceeds the compiler input budget")
                manifest = archive.read(info).replace(b"\r\n", b"\n").replace(b"\r", b"\n")
                headers = manifest.replace(b"\n ", b"").splitlines()
                if any(line.lower().startswith(b"class-path:") for line in headers):
                    raise ValueError(f"{label} manifest has an external compiler class path")
            elif info.filename.upper() == "META-INF/INDEX.LIST":
                raise ValueError(f"{label} has an external compiler archive index")


def official_paper_133_key(root, work, api, verifier, build_number):
    with api.open("rb") as stream:
        api_sha = hashlib.file_digest(stream, "sha256").hexdigest()
    if build_number != 133 or api_sha != PAPER_133_API:
        raise ValueError("official Paper 133 compiler mode requires build 133 and its pinned API")
    # Read a held no-follow server handle through the same bounded verifier,
    # with its independently fixed official digest, never just a nested pin
    # provided by a repacked archive. Inspect only the verified snapshot.
    server = work / "verified-server.jar"
    fd = os.open(root, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        with server.open("xb") as snapshot:
            verifier.verify_file(fd, "paper.jar", "server", PAPER_133_SERVER, set(), 0, snapshot)
    finally:
        os.close(fd)
    with zipfile.ZipFile(server) as archive:
        entries = [info for info in archive.infolist() if info.filename == PAPER_133_KEY_ENTRY]
        if len(entries) != 1 or not 1 <= entries[0].file_size <= 1024 * 1024:
            raise ValueError("official Paper 133 bundle has no unique bounded Adventure Key archive")
        data = archive.read(entries[0])
    if hashlib.sha256(data).hexdigest() != PAPER_133_KEY:
        raise ValueError("official Paper 133 Adventure Key digest mismatch")
    key = work / "adventure-key.jar"
    key.write_bytes(data)
    verify_compiler_archive(key, "Adventure Key")
    return key


def build(root, pins, jdk, output, *, official_paper_133=False):
    sys.dont_write_bytecode = True
    verifier = ModuleType("paper_runtime_artifacts")
    SourceFileLoader(verifier.__name__, str(HERE / "check-paper-runtime-artifacts.py")).exec_module(verifier)
    javac = (jdk / "bin/javac").resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="morecore-paper-probe-") as work:
        work = Path(work)
        api = work / "api.jar"
        with api.open("xb") as snapshot:
            build_number, _ = verifier.verify(root, pins, api_snapshot=snapshot)
        verify_compiler_archive(api, "API")
        classpath = [api]
        if official_paper_133:
            classpath.append(official_paper_133_key(root, work, api, verifier, build_number))
        classes = work / "classes"
        classes.mkdir()
        empty = work / "empty"
        empty.mkdir()
        # Do not let inherited Java launcher options, annotation processors,
        # implicit sources or the working directory augment the class path.
        release = ["--release", "25"] if official_paper_133 else []
        subprocess.run(
            [str(javac), *release, "-proc:none", "-implicit:none", "-sourcepath", str(empty),
             "-classpath", os.pathsep.join(map(str, classpath)), "-d", str(classes),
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
    parser.add_argument("--official-paper-133", action="store_true",
                        help="include the pinned Adventure Key dependency from official Paper 1.21.11 build 133")
    args = parser.parse_args()
    try:
        build(args.artifact_root, args.pin_manifest, args.jdk, args.output,
              official_paper_133=args.official_paper_133)
    except (OSError, ValueError, UnicodeError, zipfile.BadZipFile, RuntimeError,
            subprocess.SubprocessError) as error:
        parser.exit(1, f"Native Paper probe compilation refused: {error}\n")
    print("Owned probe packaged against the pinned API. Paper was not started.")


if __name__ == "__main__":
    main()
