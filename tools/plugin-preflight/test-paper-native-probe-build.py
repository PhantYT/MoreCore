import hashlib
import json
import os
import subprocess
import sys
import tempfile
import warnings
import zipfile
from pathlib import Path


LIFECYCLE_HOST = """
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.logging.Handler;
import java.util.logging.LogRecord;
import java.util.logging.Logger;
import org.bukkit.plugin.java.JavaPlugin;

public final class OwnedNativeProbeFixture {
    private static void refuses(Runnable call, String detail) {
        try {
            call.run();
        } catch (IllegalStateException failure) {
            if (("MCORE_NATIVE_PAPER_PROBE unexpected phase " + detail).equals(failure.getMessage())) return;
            throw new AssertionError("incorrect refusal", failure);
        }
        throw new AssertionError("out-of-order callback was accepted");
    }

    private static void cycle(JavaPlugin probe) {
        refuses(probe::onDisable, "NEW at onDisable");
        refuses(probe::onEnable, "NEW at onEnable");
        probe.onLoad();
        refuses(probe::onLoad, "LOADED at onLoad");
        refuses(probe::onDisable, "LOADED at onDisable");
        probe.onEnable();
        refuses(probe::onEnable, "ENABLED at onEnable");
        probe.onDisable();
        refuses(probe::onDisable, "DISABLED at onDisable");
        refuses(probe::onLoad, "DISABLED at onLoad");
    }

    public static void main(String[] args) throws Exception {
        Logger logger = Logger.getLogger("owned.synthetic.native-probe");
        var observed = new ArrayList<String>();
        logger.setUseParentHandlers(false);
        logger.addHandler(new Handler() {
            @Override public void publish(LogRecord record) { observed.add(record.getMessage()); }
            @Override public void flush() {}
            @Override public void close() {}
        });
        String entry = "org.morecore.fixture.paper.NativePaperLifecycleProbe";
        ClassLoader host = OwnedNativeProbeFixture.class.getClassLoader();
        try {
            Class.forName(entry, false, host);
            throw new AssertionError("probe unexpectedly shares the host class path");
        } catch (ClassNotFoundException expected) {
            // The owned API stays with the host; the probe belongs to each child.
        }
        URL[] archive = {Path.of(args[0]).toUri().toURL()};
        Class<?> original;
        try (var first = new URLClassLoader(archive, host)) {
            original = Class.forName(entry, true, first);
            if (original.getClassLoader() != first || original.getSuperclass() != JavaPlugin.class) {
                throw new AssertionError("unexpected first probe class identity");
            }
            cycle((JavaPlugin) original.getDeclaredConstructor().newInstance());
        }
        try (var second = new URLClassLoader(archive, host)) {
            Class<?> fresh = Class.forName(entry, true, second);
            if (fresh.getClassLoader() != second || fresh.getSuperclass() != JavaPlugin.class
                    || fresh == original || original.isAssignableFrom(fresh)) {
                throw new AssertionError("old probe class identity leaked into replacement loader");
            }
            cycle((JavaPlugin) fresh.getDeclaredConstructor().newInstance());
        }

        var expected = new ArrayList<String>();
        for (int i = 0; i < 2; ++i) {
            for (String phase : List.of("onLoad", "onEnable", "onDisable")) {
                expected.add("MCORE_NATIVE_PAPER_PROBE " + phase);
            }
        }
        if (!expected.equals(observed)) throw new AssertionError(observed);
        System.out.println("Genuine JDK synthetic fixture: packaged probe lifecycle rejects out-of-order callbacks and reloads");
        System.out.println("Genuine JDK synthetic fixture: packaged probe reload has a fresh class identity and shares only the owned API");
    }
}
"""

here = Path(__file__).resolve().parent
jdk = Path(sys.argv[1])
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    classes, inputs = root / "classes", root / "inputs"
    classes.mkdir()
    inputs.mkdir()
    (inputs / "cache").mkdir()
    (inputs / "cache" / "entry").write_bytes(b"owned synthetic cache entry")
    stubs = {
        "org.bukkit.Bukkit": "public class Bukkit {}",
        "org.bukkit.plugin.java.JavaPlugin": """public class JavaPlugin {
              public void onLoad() {} public void onEnable() {} public void onDisable() {}
              public java.util.logging.Logger getLogger() {
                  return java.util.logging.Logger.getLogger("owned.synthetic.native-probe");
              } }""",
        "io.papermc.paper.plugin.bootstrap.PluginBootstrap": "public interface PluginBootstrap {}",
        "io.papermc.paper.plugin.loader.PluginLoader": "public interface PluginLoader {}",
    }
    sources = []
    for stem, body in stubs.items():
        package, name = stem.rsplit(".", 1)
        file = root / (name + ".java")
        file.write_text("package " + package + "; " + body)
        sources.append(file)
    subprocess.run([jdk / "bin/javac", "-proc:none", "-d", classes, *sources], check=True)
    api, server = inputs / "api.jar", inputs / "server.jar"
    def archive_api(manifest):
        with zipfile.ZipFile(api, "w") as archive:
            for path in classes.rglob("*.class"):
                archive.write(path, path.relative_to(classes))
            archive.writestr("META-INF/MANIFEST.MF", manifest)
    archive_api("Manifest-Version: 1.0\n\n")
    with zipfile.ZipFile(server, "w") as archive:
        archive.writestr("io/papermc/paperclip/Paperclip.class", b"\xca\xfe\xba\xbe")
    def pin(path): return {"path": str(path.relative_to(inputs)), "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}
    pins = root / "pins.json"
    def pinned(build=1):
        pins.write_text(json.dumps({"schema": 1, "minecraft": "1.21.11", "paper_build": build,
                                    "server": pin(server), "api": pin(api), "cache":[pin(inputs / "cache/entry")]}))
    pinned()
    probe = root / "probe.jar"
    argv = [sys.executable, "-B", here / "build-paper-native-probe.py", inputs, pins, jdk, probe]
    def invoke(): return subprocess.run(argv, capture_output=True, text=True)
    pinned(build=133)
    unsupported = subprocess.run([*argv, "--official-paper-133"], capture_output=True, text=True)
    pinned()
    assert unsupported.returncode == 1 and not probe.exists()
    assert "official Paper 133 compiler mode requires build 133 and its pinned API" in unsupported.stderr
    print("Genuine JDK synthetic fixture: repinned synthetic API refused by official Paper 133 compiler mode")
    shipped = invoke()
    assert shipped.returncode == 0, shipped.stderr
    with zipfile.ZipFile(probe) as archive:
        assert sorted(archive.namelist()) == [
            "org/morecore/fixture/paper/NativePaperLifecycleProbe$Phase.class",
            "org/morecore/fixture/paper/NativePaperLifecycleProbe.class", "plugin.yml"]
    # Execute only the probe just built from repository-owned sources against
    # the synthetic API. No real Paper server or arbitrary archive is invoked.
    host_source = root / "OwnedNativeProbeFixture.java"
    host_source.write_text(LIFECYCLE_HOST, encoding="utf-8")
    host_classes = root / "host-classes"
    env = {"PATH": os.defpath, "LANG": "C", "HOME": str(root)}
    subprocess.run([jdk / "bin/javac", "-proc:none", "-cp", api, "-d", host_classes, host_source],
                   cwd=root, env=env, check=True, timeout=20)
    launched = subprocess.run([jdk / "bin/java", "-cp", os.pathsep.join(map(str, (host_classes, api))),
                               "OwnedNativeProbeFixture", probe],
                              cwd=root, env=env, capture_output=True, text=True, timeout=20)
    exact = "Genuine JDK synthetic fixture: packaged probe lifecycle rejects out-of-order callbacks and reloads"
    identity = "Genuine JDK synthetic fixture: packaged probe reload has a fresh class identity and shares only the owned API"
    assert launched.returncode == 0 and not launched.stderr and launched.stdout.splitlines() == [exact, identity], launched
    print(exact, identity, sep="\n")
    snapshot = probe.read_bytes()
    already = invoke()
    assert already.returncode == 1 and probe.read_bytes() == snapshot
    rebuilt = root / "rebuilt.jar"
    original_umask = os.umask(0o077)
    try:
        second = subprocess.run([*argv[:-1], rebuilt], capture_output=True, text=True)
    finally:
        os.umask(original_umask)
    assert second.returncode == 0, second.stderr
    assert rebuilt.read_bytes() == snapshot
    with zipfile.ZipFile(rebuilt) as archive:
        for info in archive.infolist():
            assert info.date_time == (1980, 1, 1, 0, 0, 0)
            assert info.create_system == 3 and info.external_attr >> 16 == 0o100644
            assert info.compress_type == zipfile.ZIP_STORED
    probe.unlink()
    archive_api("Manifest-Version: 1.0\r\nClAss-PaTh: phantom\r\n .jar\r\n\r\n")
    assert "digest mismatch" in invoke().stderr and not probe.exists()
    pinned()
    assert "external compiler class path" in invoke().stderr and not probe.exists()
    print("Genuine JDK synthetic fixture: reproducible output, no overwrite, digest and external path refusal")
    archive_api("Manifest-Version: 1.0\n\n")
    with warnings.catch_warnings():
        warnings.filterwarnings("ignore", message="Duplicate name:", category=UserWarning)
        with zipfile.ZipFile(api, "a") as archive:
            archive.writestr("owned/Unused.class", b"first")
            archive.writestr("owned/Unused.class", b"second")
    pinned()
    ambiguous = invoke()
    assert ambiguous.returncode == 1 and not probe.exists()
    assert "API contains duplicate compiler entry: owned/Unused.class" in ambiguous.stderr
    print("Genuine JDK synthetic fixture: repinned duplicate compiler entry refused without output")

    archive_api("Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n")
    superclass = "org/bukkit/plugin/java/JavaPlugin.class"
    overlay = "META-INF/versions/25/" + superclass
    with zipfile.ZipFile(api, "a") as archive:
        archive.write(classes / superclass, overlay)
    pinned()
    versioned = invoke()
    assert versioned.returncode == 1 and not probe.exists()
    assert f"API contains a versioned compiler class: {overlay}" in versioned.stderr
    print("Genuine JDK synthetic fixture: repinned versioned API class refused without output")

    # Inject a write failure after one real ZIP entry. No partial public JAR
    # or private staging directory should remain even though the ZIP was open.
    from runpy import run_path
    from unittest.mock import patch

    publish_probe = run_path(str(here / "build-paper-native-probe.py"))["publish_probe"]
    expected = {"owned/First.class", "owned/Second.class"}
    for name in expected:
        (classes / name).parent.mkdir(exist_ok=True)
        (classes / name).write_bytes(b"synthetic class bytes")
    real_writestr = zipfile.ZipFile.writestr

    def broken_writestr(archive, entry, data):
        assert not probe.exists()
        if entry.filename == "owned/Second.class":
            raise OSError("injected ZIP write failure")
        return real_writestr(archive, entry, data)

    with patch.object(zipfile.ZipFile, "writestr", broken_writestr):
        try:
            publish_probe(probe, classes, expected)
        except OSError as error:
            assert str(error) == "injected ZIP write failure"
        else:
            raise AssertionError("fault injection was not observed")
    assert not probe.exists() and not list(root.glob(".morecore-paper-probe-*"))
    print("Genuine JDK synthetic fixture: interrupted ZIP staging leaves no published or temporary archive")

    # An otherwise valid fixed JAR must never be published with a descriptor
    # pointing away from the owned class, or with a duplicate main field.
    descriptor_dir = root / "descriptor-input"
    descriptor_dir.mkdir()
    descriptor = descriptor_dir / "plugin.yml"
    original = (here / "paper-native-fixture" / "plugin.yml").read_text(encoding="utf-8")
    main = "main: org.morecore.fixture.paper.NativePaperLifecycleProbe"
    for changed in (original.replace(main, "main: invalid.Other"), original + main + "\n"):
        descriptor.write_text(changed, encoding="utf-8")
        with patch.dict(publish_probe.__globals__, FIXTURE=descriptor_dir):
            try:
                publish_probe(probe, classes, expected)
            except ValueError as error:
                assert str(error) == "owned probe descriptor does not match the fixed lifecycle entrypoint"
            else:
                raise AssertionError("incorrect probe descriptor was accepted")
        assert not probe.exists() and not list(root.glob(".morecore-paper-probe-*"))
    print("Genuine JDK synthetic fixture: wrong or duplicate descriptor main cannot be published")
