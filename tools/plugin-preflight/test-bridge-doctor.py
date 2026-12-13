"""Loopback-free CLI fixture for the JDK layout command; no launcher is executed."""
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile

binary, real = map(lambda value: Path(value).resolve(), sys.argv[1:3])
with tempfile.TemporaryDirectory(prefix="morecore-bridge-doctor-") as tmp:
    root = Path(tmp)
    home = root / "synthetic JDK"
    for relative in ("bin", "lib/server"):
        (home / relative).mkdir(parents=True)
    modules = home / "lib/modules"
    with (real / "lib/modules").open("rb") as file:
        image_header = file.read(28)
    _, _, _, _, table, locations, strings = struct.unpack("<7I", image_header)
    image_index_end = 28 + 8 * table + locations + strings

    def synthetic_image(header, length):
        with modules.open("wb") as file:
            file.write(header)
            file.truncate(length)

    # The test admits only the header and declared shape; it does not fabricate valid modules.
    synthetic_image(image_header, image_index_end + 1)
    for launcher in ("java", "javac"):
        # Copy trusted local native bytes for the otherwise synthetic layout.
        path = home / "bin" / launcher
        shutil.copyfile(real / "bin" / launcher, path)
        path.chmod(0o755)
    jli = home / "lib/libjli.so"
    real_jli = real / "lib/libjli.so"
    shutil.copyfile(real_jli, jli)
    release = home / "release"
    template = (real / "release").read_text()
    release.write_text(template)
    native = home / "lib/server/libjvm.so"
    header = bytearray((real / "lib/server/libjvm.so").open("rb").read(64))
    native.write_bytes(header)

    def invoke(*args):
        return subprocess.run(
            [binary, "bridge-doctor", *args], cwd=root,
            env={**os.environ, "JAVA_HOME": str(root / "not-the-tested-home")},
            capture_output=True, text=True, timeout=5,
        )

    for positive in (real, home):
        run = invoke(positive)
        assert run.returncode == 0, run.stderr
        assert "static layout OK" in run.stdout and "No JVM was launched or loaded." in run.stdout
    assert invoke("--help").returncode == 0
    assert invoke().returncode == invoke(home, "extra").returncode == 2

    for bad in (
        template + 'JAVA_VERSION="25"\n',
        'JAVA_VERSION="25-ea"\n' + '\n'.join(line for line in template.splitlines() if not line.startswith("JAVA_VERSION=")),
        " " * 65537,
    ):
        release.write_text(bad)
        assert invoke(home).returncode == 1
    release.write_text(template)

    synthetic_image(image_header, image_index_end)
    assert invoke(home).returncode == 1
    synthetic_image(b"not an image", 12)
    assert invoke(home).returncode == 1
    wrong = bytearray(image_header)
    struct.pack_into("<I", wrong, 4, 0x00010001)
    synthetic_image(wrong, image_index_end + 1)
    assert invoke(home).returncode == 1
    synthetic_image(image_header, image_index_end + 1)
    assert invoke(home).returncode == 0

    struct.pack_into("<H", header, 18, 0)
    native.write_bytes(header)
    assert invoke(home).returncode == 1
    native.write_bytes(header[:12])
    assert invoke(home).returncode == 1
    native.write_bytes((real / "lib/server/libjvm.so").open("rb").read(64))

    jli.unlink()
    run = invoke(home)
    assert "libjli.so" in run.stderr and run.returncode == 1
    jli.symlink_to(real_jli)
    assert invoke(home).returncode == 1
    jli.unlink()
    with real_jli.open("rb") as file:
        jli.write_bytes(file.read(16))
    assert invoke(home).returncode == 1
    shutil.copyfile(real_jli, jli)
    assert invoke(home).returncode == 0

    javac = home / "bin/javac"
    # Executable text must be rejected structurally, never executed.
    javac.write_text("#!/bin/sh\ntouch launched\n")
    assert invoke(home).returncode == 1
    # A renamed native JVM library has no PT_INTERP launcher record.
    shutil.copyfile(real / "lib/server/libjvm.so", javac)
    assert invoke(home).returncode == 1
    shutil.copyfile(real / "bin/javac", javac)
    assert invoke(home).returncode == 0
    javac.chmod(0o644)
    assert invoke(home).returncode == 1
    javac.unlink()
    assert invoke(home).returncode == 1
    javac.symlink_to(real / "bin/javac")
    assert invoke(home).returncode == 1
    assert not (root / "launched").exists()

print("Offline JDK doctor: real Linux JDK, native launcher, Linux libjli, JIMAGE and rejection cases passed")
