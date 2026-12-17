import hashlib
import json
import os
import subprocess
import sys
import tempfile
import warnings
import zipfile
from pathlib import Path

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
              public java.util.logging.Logger getLogger() {return null;} }""",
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
    def pinned():
        pins.write_text(json.dumps({"schema": 1, "minecraft": "1.21.11", "paper_build": 1,
                                    "server": pin(server), "api": pin(api), "cache":[pin(inputs / "cache/entry")]}))
    pinned()
    probe = root / "probe.jar"
    argv = [sys.executable, "-B", here / "build-paper-native-probe.py", inputs, pins, jdk, probe]
    def invoke(): return subprocess.run(argv, capture_output=True, text=True)
    shipped = invoke()
    assert shipped.returncode == 0, shipped.stderr
    with zipfile.ZipFile(probe) as archive:
        assert sorted(archive.namelist()) == [
            "org/morecore/fixture/paper/NativePaperLifecycleProbe$Phase.class",
            "org/morecore/fixture/paper/NativePaperLifecycleProbe.class", "plugin.yml"]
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
