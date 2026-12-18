"""Static-only candidate gate; does not initialize or execute PlaceholderAPI."""
from hashlib import sha256
from pathlib import Path
import os
import subprocess
import sys
import tempfile
from zipfile import ZipFile

SIZE = 159446
PIN = "8abc7422e2db496a35b7df0e8a9a1facf2938d1169c7ff43bde8635bc9902406"
MAIN = "me.clip.placeholderapi.PlaceholderAPIPlugin"
API = "me.clip.placeholderapi.PlaceholderAPI"
SAFETY = "me.clip.placeholderapi.util.ExpansionSafetyCheck"


def require(condition, reason):
    if not condition:
        raise SystemExit(f"PlaceholderAPI static preflight refused: {reason}")


def check(archive, java):
    require(archive.is_file() and not archive.is_symlink(), "expected a local regular JAR")
    with archive.open("rb") as stream:
        data = stream.read(SIZE + 1)
    require(len(data) == SIZE and sha256(data).hexdigest() == PIN, "release pin mismatch")
    with tempfile.TemporaryDirectory(prefix="morecore-papi-static-") as tmp:
        staged = Path(tmp) / "pinned.jar"
        staged.write_bytes(data)
        with ZipFile(staged) as jar:
            def read(name):
                return jar.read(name).decode("utf-8").splitlines()

            descriptor = read("plugin.yml")
            require(all(line in descriptor for line in ("name: PlaceholderAPI", f'main: "{MAIN}"',
                        "version: 2.12.3", 'api-version: "1.13"', "  placeholderapi:",
                        '    aliases: ["papi"]')), "descriptor drift")
            require(jar.read(MAIN.replace(".", "/") + ".class")[:8] ==
                    bytes.fromhex("cafebabe00000034"), "not the expected Java 8 main header")
            require(all(line in read("config.yml") for line in ("check_updates: true", "cloud_enabled: true",
                        "detect_malicious_expansions: true")), "network-related config defaults differ")
        # Java runs the JDK disassembler module; the artifact is data for javap, not JVM classpath.
        report = subprocess.run([java, "-m", "jdk.jdeps/com.sun.tools.javap.Main",
                                 "-classpath", staged, "-p", "-s", "-c", MAIN, API, SAFETY],
                                cwd=tmp, env={"PATH": os.defpath, "LANG": "C", "LC_ALL": "C"},
                                stdin=subprocess.DEVNULL, capture_output=True, text=True,
                                encoding="utf-8", timeout=20, check=True).stdout
        for anchor in (
            "UniversalScheduler.getScheduler:", "ExpansionSafetyCheck.runChecks:()Z",
            "BukkitAudiences.create:", "BukkitAudiences.close:", "UpdateChecker.fetch:()V",
            "CloudExpansionManager.load:()V", "org/bstats/bukkit/Metrics.",
            "java/net/URL.openConnection:", "PlaceholderAPIConfig.detectMaliciousExpansions:()Z",
            "TaskScheduler.cancelTasks:", "public void onLoad();", "public void onEnable();",
            "public void onDisable();", "public static java.lang.String setPlaceholders("
            "org.bukkit.OfflinePlayer, java.lang.String);",
            "descriptor: (Lorg/bukkit/OfflinePlayer;Ljava/lang/String;)Ljava/lang/String;",
        ):
            require(anchor in report, f"missing ABI marker {anchor}")
    print("PASS: PlaceholderAPI 2.12.3 exact static pin, lifecycle/egress blockers and public parse ABI; not launched.")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: check-pinned-papi.py /absolute/PlaceholderAPI.jar /absolute/jdk/bin/java")
    check(Path(sys.argv[1]).absolute(), Path(sys.argv[2]).resolve(strict=True))
