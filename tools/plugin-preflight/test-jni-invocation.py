"""Run a trusted local Linux JDK's real Invocation API in an isolated child."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

binary, java_home = (Path(s).resolve() for s in sys.argv[1:3])
source = Path(__file__).with_name("jni_invocation_probe.c").resolve()
cc = shutil.which("cc")
assert sys.platform == "linux" and cc is not None, "Install a local C compiler on Linux"
with tempfile.TemporaryDirectory(prefix="morecore-jni-probe-") as temp:
    root = Path(temp)
    # Start clean: JVM option variables, classpath and loader injection variables are not inherited.
    env = {"PATH": os.defpath, "LANG": "C", "LC_ALL": "C", "HOME": temp, "TMPDIR": temp}

    def run(*cmd, timeout=15):
        return subprocess.run(cmd, env=env, cwd=root, capture_output=True, text=True, timeout=timeout)

    doctor = run(binary, "bridge-doctor", java_home)
    assert doctor.returncode == 0 and "static layout OK" in doctor.stdout, doctor.stderr
    probe = root / "probe"
    result = run(cc, "-std=c17", "-Wall", "-Wextra", "-Werror", "-pedantic",
                 "-I", java_home / "include", "-I", java_home / "include/linux",
                 source, "-o", probe, "-ldl")
    assert result.returncode == 0, result.stderr

    started = run(probe, java_home / "lib/server/libjvm.so")
    match = re.fullmatch(r"JNI invocation: 0 -> 1 -> 0; interface 0x([0-9a-f]{8})\n", started.stdout)
    assert started.returncode == 0 and match and int(match[1], 16) >= 0x00180000, started.stderr

    missing = run(probe, root / "nonexistent.so")
    assert missing.returncode == 1 and not missing.stdout and "Could not load" in missing.stderr
    stub = root / "stub.c"
    stub.write_text("int unrelated_symbol(void) { return 1; }\n")
    no_exports = root / "no-exports.so"
    built = run(cc, "-std=c17", "-Wall", "-Wextra", "-Werror", "-shared", "-fPIC",
                stub, "-o", no_exports)
    assert built.returncode == 0, built.stderr
    denied = run(probe, no_exports)
    assert denied.returncode == 1 and not denied.stdout and "exports are missing" in denied.stderr
    print(started.stdout.strip())

print("Offline JNI invocation: real JDK child, nonexistent library and missing exports passed")
