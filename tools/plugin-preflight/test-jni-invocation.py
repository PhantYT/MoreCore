"""Run a trusted local Linux JDK's real Invocation API in an isolated child."""
import argparse
import os
import runpy
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("binary", type=Path)
parser.add_argument("java_home", type=Path)
parser.add_argument("--rustc", type=Path, help="absolute path to a trusted native rustc (not a rustup shim)")
args = parser.parse_args()
binary, java_home = args.binary.resolve(), args.java_home.resolve()
if args.rustc is not None and not args.rustc.is_absolute():
    parser.error("--rustc must be absolute")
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

    # A probe built without its fixture must report refusal after a clean shutdown.
    absent = run(probe, java_home / "lib/server/libjvm.so", "--fixture")
    assert absent.returncode == 1 and not absent.stdout and "isolated JVM shut down" in absent.stderr

    def compile_fixture(source_name, classes, relative, release="17"):
        classes.mkdir()
        java_fixture = Path(__file__).with_name(source_name + ".java").resolve()
        compiled = run(java_home / "bin/javac", "-proc:none", "--release", release,
                       "-d", classes, java_fixture)
        assert compiled.returncode == 0, compiled.stderr
        assert [str(p.relative_to(classes)) for p in classes.rglob("*.class")] == [relative]
        data = (classes / relative).read_bytes()
        assert data.startswith(bytes.fromhex("cafebabe")) and 1 <= len(data) <= 8192
        return data

    def write_header(data, array_name, header_name):
        assert 1 <= len(data) <= 8192
        signed = [str(n if n < 128 else n - 256) for n in data]
        (root / header_name).write_text(
            f"static const jbyte {array_name}[] = {{\n" +
            "".join("    " + ", ".join(signed[i:i+16]) + ",\n" for i in range(0, len(signed), 16)) +
            "};\n"
        )

    def embed_fixture(source_name, classes, array_name, header_name):
        data = compile_fixture(source_name, classes, "morecore/bridgefixture/" + source_name + ".class")
        write_header(data, array_name, header_name)

    classes = root / "classes"
    embed_fixture("FixedJniCallback", classes, "owned_fixture", "fixed_jni_fixture_bytes.h")
    callback_probe = root / "callback-probe"
    built = run(cc, "-std=c17", "-Wall", "-Wextra", "-Werror", "-pedantic",
                "-DMC_JNI_CALLBACK_FIXTURE=1", "-I", root,
                "-I", java_home / "include", "-I", java_home / "include/linux",
                source, "-o", callback_probe, "-ldl", "-pthread")
    assert built.returncode == 0, built.stderr
    tested = run(callback_probe, java_home / "lib/server/libjvm.so", "--fixture")
    assert tested.returncode == 0, tested.stderr
    lines = tested.stdout.splitlines()
    assert len(lines) == 4 and lines[0].startswith("JNI invocation: 0 -> 1 -> 0;")
    assert lines[1] == "JNI fixture: phase 0 -> 3 -> 8; invalid transition exception caught and cleared"
    assert lines[2] == "JNI owned upcall: 0,75,86,0; 4 calls; unregistered"
    print(lines[1])
    print(lines[2])
    assert lines[3] == "JNI worker attachment: detached -> attached -> detached; exception cleared before phase 8 -> 13 -> 21"
    print(lines[3])

    if args.rustc is not None:
        embed_fixture("FixedPlacementRequest", root / "placement", "owned_placement", "fixed_jni_placement_bytes.h")
        loader = compile_fixture("J0OwnedArchiveLifecycle", root / "archive-loader", "J0OwnedArchiveLifecycle.class")
        write_header(loader, "owned_archive_loader", "fixed_jni_archive_loader_bytes.h")
        entry = "owned/ArchiveFixturePlugin.class"
        callback_class = compile_fixture("ArchiveFixturePlugin", root / "archive-class", entry)
        deferred = root / "DeferredArchiveFixture.java"
        deferred.write_text("package owned; public final class DeferredArchiveFixture {}", encoding="utf-8")
        deferred_classes = root / "deferred-classes"
        compiled = run(java_home / "bin/javac", "-proc:none", "--release", "17", "-d", deferred_classes, deferred)
        assert compiled.returncode == 0, compiled.stderr
        deferred_entry = "owned/DeferredArchiveFixture.class"
        deferred_data = (deferred_classes / deferred_entry).read_bytes()
        assert deferred_data.startswith(bytes.fromhex("cafebabe")) and 1 <= len(deferred_data) <= 8192
        owned_jar = root / "own-input.jar"
        with zipfile.ZipFile(owned_jar, "w") as packed:
            packed.writestr(zipfile.ZipInfo(entry), callback_class)
            packed.writestr(zipfile.ZipInfo(deferred_entry), deferred_data)
            packed.writestr(zipfile.ZipInfo("owned/lifecycle-context.fixture"), b"archive-only")
        # Keep the existing standalone archive entry point as a regression.
        standalone = run(java_home / "bin/java", "-cp", root / "archive-loader", "J0OwnedArchiveLifecycle", owned_jar)
        assert standalone.returncode == 0 and not standalone.stderr, standalone.stderr
        close_line = "Owned archive close: existing class identity retained, new class definition refused."
        load_failure = "Owned archive load failure: no enable or stop, loader closed, fresh instance succeeds."
        assert standalone.stdout.splitlines() == [
            "Owned archive: reflection is inert; load, enable, stop run in order.",
            close_line,
            load_failure,
        ], standalone.stdout
        print(close_line, load_failure, sep="\n")
        # A single-archive fixture must never resolve paths named by that archive.
        for hidden_entry, contents, reason in [
            ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\nClass-Path: side.jar\n\n",
             "owned archive cannot declare Class-Path"),
            ("META-INF/INDEX.LIST", b"JarIndex-Version: 1.0\n\nside.jar\nowned\n",
             "owned archive cannot declare an index"),
        ]:
            refusal_jar = root / "owned-refusal.jar"
            with zipfile.ZipFile(refusal_jar, "w") as packed:
                packed.writestr(entry, callback_class)
                packed.writestr(hidden_entry, contents)
            refused = run(java_home / "bin/java", "-cp", root / "archive-loader",
                          "J0OwnedArchiveLifecycle", refusal_jar)
            assert refused.returncode != 0 and not refused.stdout and reason in refused.stderr
            refusal_jar.unlink()
        write_header(owned_jar.read_bytes(), "owned_archive", "fixed_jni_archive_bytes.h")
        # Neither original JAR nor the standalone loader's classpath is needed by JNI.
        owned_jar.unlink()
        foreign = compile_fixture("FixedForeignCall", root / "foreign",
                                  "morecore/bridgefixture/FixedForeignCall.class", release="25")
        write_header(foreign, "owned_foreign", "fixed_jni_foreign_bytes.h")
        owned_pair = runpy.run_path(str(Path(__file__).with_name("test-owned-dependency-lifecycle.py")))
        pair_dir = root / "dependency-fixture"
        pair = owned_pair["build_owned_archives"](pair_dir, java_home, env=env)
        for data, role in zip(pair, ("host", "provider", "consumer", "empty"), strict=True):
            write_header(data, f"owned_dependency_{role}", f"fixed_jni_dependency_{role}_bytes.h")
        typed_object = root / "typed-probe.o"
        built = run(cc, "-std=c17", "-Wall", "-Wextra", "-Werror", "-pedantic",
                    "-DMC_JNI_CALLBACK_FIXTURE=1", "-DMC_JNI_RUST_DECISION_FIXTURE=1",
                    "-Dmain=morecore_owned_probe_main", "-I", root,
                    "-I", java_home / "include", "-I", java_home / "include/linux",
                    "-pthread", "-c", source, "-o", typed_object)
        assert built.returncode == 0, built.stderr
        typed_rust = Path(__file__).with_name("jni_owned_decision_fixture.rs").resolve()
        typed_binary = root / "typed-probe"
        linked = run(args.rustc, "--edition=2024", "-Dwarnings", "-Cpanic=abort",
                     "-Clink-arg=" + str(typed_object), "-Clink-arg=-ldl", "-Clink-arg=-pthread",
                     typed_rust, "-o", typed_binary)
        assert linked.returncode == 0, linked.stderr
        decision = run(typed_binary, java_home / "lib/server/libjvm.so")
        extra = "JNI Rust decision: allow, cancel, invalid, exception, allow after clear"
        assert decision.returncode == 0 and not decision.stderr, decision.stderr
        scope = "JNI Rust request: 12 exact immutable coordinate objects and scope decisions"
        lifecycle = "JNI owned archive: two isolated runs; load-enable-stop, failed-enable-abort, clean reload"
        foreign_result = "Java FFM: Rust lease scopes, callback exception cleanup, revocation and fresh budget"
        context = "JNI owned archive scope: private resource isolated; callback context restored on success and failure"
        dependency = "JNI owned dependency: missing preflight, joined/isolated classpaths, provider/consumer cleanup and reload"
        assert decision.stdout.splitlines() == [*lines, extra, scope, foreign_result, lifecycle, context, dependency], decision.stdout
        print(foreign_result)
        assert not list(root.glob("owned-archive-*")), "temporary owned archive was not removed"
        print(lifecycle)
        print(context)
        print(dependency)
        assert not list(root.glob("owned-dependency-*"))
        print(extra)
        print(scope)

    isolated_source = Path(__file__).with_name("J0ClassIsolationFixture.java").resolve()
    isolation = root / "isolation"
    isolation.mkdir()
    compiled = run(java_home / "bin/javac", "-proc:none", "--release", "17",
                   "-d", isolation, isolated_source)
    assert compiled.returncode == 0, compiled.stderr
    isolation_cp = os.pathsep.join(map(str, (isolation, classes)))
    isolated = run(java_home / "bin/java", "-cp", isolation_cp, "J0ClassIsolationFixture")
    expected = [
        "J0 owned callback context: isolated on entry, restored after success and failure",
        "J0 owned config: identical resource name isolated per loader; wrong context refused",
        "J0 owned nested context: failed and successful inner calls restore the outer loader",
        "J0 owned overlapping contexts: threads retain separate loaders, config and static state",
        "J0 owned scheduler context: lazy worker starts and resumes in host scope, owned callback gets its own loader",
        "J0 owned scheduler cancellation: running callback interrupted, worker context restored, no stale effect",
        "J0 owned scheduler replacement: queued old registration refused, replacement dispatched in its own loader",
        "J0 owned scheduler result: replacement refuses an already-computed old callback result",
        "J0 owned callback context replacement: previous loader restored after success and failure, including null",
        "J0 owned class identity: repeated stable; static state isolated; platform shared",
    ]
    assert isolated.returncode == 0 and not isolated.stderr and isolated.stdout.splitlines() == expected, (
        isolated.stdout, isolated.stderr
    )
    print(*expected, sep="\n")

print("Offline JNI invocation: real JDK child, nonexistent library and missing exports passed")
print("Offline JNI callback: unembedded fixture refused, exact owned phase transition and recovery passed")
