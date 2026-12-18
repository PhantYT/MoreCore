"""Static-only candidate gate; does not initialize or execute PlaceholderAPI."""
from hashlib import sha256
from pathlib import Path
import argparse
from contextlib import contextmanager
import os
import re
import stat
import subprocess
import tempfile
from zipfile import ZipFile

SIZE = 159446
PIN = "8abc7422e2db496a35b7df0e8a9a1facf2938d1169c7ff43bde8635bc9902406"
RUNTIME_SIZE = 1160690
RUNTIME_PIN = "fde03259f5af6938f3c33eeb4d814000a1adabf1d2304ce14970be81f609a437"
METRICS = "me.clip.placeholderapi.metrics.bukkit.Metrics"
METRICS_BASE = "me.clip.placeholderapi.metrics.MetricsBase"
MAIN = "me.clip.placeholderapi.PlaceholderAPIPlugin"
API = "me.clip.placeholderapi.PlaceholderAPI"
SAFETY = "me.clip.placeholderapi.util.ExpansionSafetyCheck"


def require(condition, reason):
    if not condition:
        raise SystemExit(f"PlaceholderAPI static preflight refused: {reason}")


PROFILE = {
    "PlaceholderAPI": b"check_updates: false\ncloud_enabled: false\ndetect_malicious_expansions: true\n",
    "bStats": b"enabled: false\nserverUuid: '00000000-0000-4000-8000-000000000001'\n",
}


@contextmanager
def opened_profile_path(path, flags, parent=None):
    try:
        fd = os.open(path, flags | os.O_NOFOLLOW | os.O_CLOEXEC, dir_fd=parent)
    except OSError as error:
        raise SystemExit(f"PlaceholderAPI static preflight refused: unsafe profile entry {path}: "
                         f"{error.strerror}") from None
    try:
        yield fd
    finally:
        os.close(fd)


def check_profile(path):
    # This is the config-only staging witness, not a launch ticket or an OS sandbox.
    # No path traversal beneath the supplied root: every child is opened relative to its owner FD.
    def owner_mode(fd, mode):
        info = os.fstat(fd)
        require(info.st_uid == os.geteuid() and stat.S_IMODE(info.st_mode) == mode,
                "profile owner or permissions differ")
        return info

    require(os.name == "posix" and all(hasattr(os, flag) for flag in (
        "O_NOFOLLOW", "O_DIRECTORY", "O_NONBLOCK", "O_CLOEXEC")),
        "config profile check needs POSIX no-follow directory opens")
    with opened_profile_path(path, os.O_RDONLY | os.O_DIRECTORY) as root:
        owner_mode(root, 0o700)
        require(set(os.listdir(root)) == PROFILE.keys(),
                "profile may contain only the two config directories")
        for plugin, expected in PROFILE.items():
            with opened_profile_path(plugin, os.O_RDONLY | os.O_DIRECTORY, root) as folder:
                owner_mode(folder, 0o700)
                require(os.listdir(folder) == ["config.yml"],
                        "each profile directory must contain only config.yml; expansions must be absent")
                with opened_profile_path("config.yml", os.O_RDONLY | os.O_NONBLOCK, folder) as file:
                    info = owner_mode(file, 0o600)
                    require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_size == len(expected),
                            "profile config is not an exact single-link regular file")
                    require(os.read(file, len(expected) + 1) == expected, "profile config bytes differ")
    print("PASS: PlaceholderAPI config-only staging tree is exact; not a launch ticket.")


def check_startup_guards(report):
    # Exact disassembly witnesses for this pin, not a generic control-flow proof.
    def witness(*lines):
        return r"\n".join(r" +" + line for line in lines)

    guards = {
        "eCloud disabled branch": witness(
            r"32: invokevirtual .*PlaceholderAPIConfig.isCloudEnabled:.*",
            r"35: ifeq +45", r"38: aload_0", r"39: invokevirtual .*getCloudExpansionManager:.*",
            r"42: invokevirtual .*CloudExpansionManager.load:.*", r"45: aload_0"),
        "updater disabled branch": witness(
            r"49: invokevirtual .*PlaceholderAPIConfig.checkUpdates:.*",
            r"52: ifeq +66", r"55: new .*UpdateChecker.*",
            r"58: dup", r"59: aload_0", r"60: invokespecial .*UpdateChecker.*",
            r"63: invokevirtual .*UpdateChecker.fetch:.*", r"66: return"),
        "absent expansions path returns before URL": witness(
            r"26: ldc .*String expansions", r"28: invokespecial .*java/io/File.*",
            r"31: astore_1", r"32: aload_1", r"33: invokevirtual .*java/io/File.exists:.*",
            r"36: ifne +41", r"39: iconst_0", r"40: ireturn", r"41: new .*java/net/URI"),
        "bStats disabled branch": witness(
            r"126: iload +4", r"128: ifeq +135", r"131: aload_0",
            r"132: invokespecial .*startSubmitting:.*", r"135: return"),
    }
    for name, evidence in guards.items():
        require(re.search(evidence, report), f"missing exact startup guard: {name}")
    require("String bStats" in report and "String serverUuid" in report
            and "String enabled" in report, "missing bStats configuration entries")


def check_parse_surface(disassemble):
    replacer = "me.clip.placeholderapi.replacer.CharsReplacer"
    manager = "me.clip.placeholderapi.expansion.manager.LocalExpansionManager"

    def method(report, signature, *anchors):
        # Split on blank lines; bytecode, descriptor and exception table share one section.
        matches = [part for part in report.split("\n\n") if part.lstrip().startswith(signature)]
        require(len(matches) == 1, f"exact method section missing: {signature}")
        pos = 0
        for anchor in anchors:
            found = matches[0].find(anchor, pos)
            require(found >= 0, f"missing parse surface marker: {signature}: {anchor}")
            pos = found + len(anchor)

    plugin, api, chars, local = (disassemble(cls) for cls in (MAIN, API, replacer, manager))
    method(plugin, "public void onLoad();", "saveDefaultConfig:()V",
           "ExpansionSafetyCheck.runChecks:()Z", "putstatic", "Field instance:")
    method(plugin, "public void onDisable();", "LocalExpansionManager.kill:()V",
           "HandlerList.unregisterAll:", "TaskScheduler.cancelTasks:", "BukkitAudiences.close:",
           "50: aconst_null", "51: putstatic", "Field instance:")
    method(api, "public static java.lang.String setPlaceholders(org.bukkit.OfflinePlayer, java.lang.String);",
           "Field REPLACER_PERCENT:", "PlaceholderAPIPlugin.getInstance:",
           "PlaceholderAPIPlugin.getLocalExpansionManager:", "Objects.requireNonNull:",
           "InvokeDynamic #0:apply:", "Replacer.apply:")
    bootstrap = disassemble(API, verbose=True).split("BootstrapMethods:\n", 1)
    require(len(bootstrap) == 2 and re.search(
        r"^  0: [^\n]+LambdaMetafactory[^\n]*\n    Method arguments:\n"
        r"[^\n]+\n[^\n]+REF_invokeVirtual [^\n]+LocalExpansionManager.getExpansion:", bootstrap[1]),
        "percent parser is not bound to exact local expansion lookup")
    method(chars, "public java.lang.String apply(java.lang.String, org.bukkit.OfflinePlayer, java.util.function.Function",
           "String.indexOf:(I)I", "20: if_icmpne", "23: aload_1", "24: areturn",
           "Locale.ROOT:", "Function.apply:", "304: ifnull", "PlaceholderExpansion.onRequest:",
           "319: ifnull", "333: aload", "348: bipush", "95", "363: invokevirtual")
    method(local, "public me.clip.placeholderapi.expansion.PlaceholderExpansion getExpansion(java.lang.String);",
           "Field expansions:", "Locale.ROOT:", "Map.get:")
    method(local, "public boolean register(me.clip.placeholderapi.expansion.PlaceholderExpansion);",
           "ExpansionRegisterEvent", "PluginManager.callEvent:", "ExpansionRegisterEvent.isCancelled:", "Map.put:")
    method(local, "public boolean unregister(me.clip.placeholderapi.expansion.PlaceholderExpansion);",
           "Map.remove:", "ExpansionUnregisterEvent", "PluginManager.callEvent:")


def check(archive, java, runtime):
    require(archive.is_file() and not archive.is_symlink(), "expected a local regular JAR")
    size, pin = (RUNTIME_SIZE, RUNTIME_PIN) if runtime else (SIZE, PIN)
    with archive.open("rb") as stream:
        data = stream.read(size + 1)
    require(len(data) == size and sha256(data).hexdigest() == pin, "release pin mismatch")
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
            bundled = {name.replace(".", "/") + ".class" for name in (METRICS, METRICS_BASE)}
            bundled.add("me/clip/placeholderapi/libs/kyori/adventure/platform/bukkit/BukkitAudiences.class")
            require((bundled <= set(jar.namelist())) if runtime else bundled.isdisjoint(jar.namelist()),
                    "bundled runtime class layout differs")
        classes = [MAIN, API, SAFETY, *([METRICS, METRICS_BASE] if runtime else [])]
        # Java runs the JDK disassembler module; the artifact is data for javap, not JVM classpath.
        def disassemble(*selected, verbose=False):
            return subprocess.run([java, "-m", "jdk.jdeps/com.sun.tools.javap.Main",
                                   "-classpath", staged, "-p", "-s", "-c",
                                   *(["-v"] if verbose else []), *selected],
                                  cwd=tmp, env={"PATH": os.defpath, "LANG": "C", "LC_ALL": "C"},
                                  stdin=subprocess.DEVNULL, capture_output=True, text=True,
                                  encoding="utf-8", timeout=20, check=True).stdout

        report = disassemble(*classes)
        for anchor in (
            "UniversalScheduler.getScheduler:", "ExpansionSafetyCheck.runChecks:()Z",
            "BukkitAudiences.create:", "BukkitAudiences.close:", "UpdateChecker.fetch:()V",
            "CloudExpansionManager.load:()V",
            f"{METRICS.replace('.', '/') if runtime else 'org/bstats/bukkit/Metrics'}.",
            "java/net/URL.openConnection:", "PlaceholderAPIConfig.detectMaliciousExpansions:()Z",
            "TaskScheduler.cancelTasks:", "public void onLoad();", "public void onEnable();",
            "public void onDisable();", "public static java.lang.String setPlaceholders("
            "org.bukkit.OfflinePlayer, java.lang.String);",
            "descriptor: (Lorg/bukkit/OfflinePlayer;Ljava/lang/String;)Ljava/lang/String;",
        ):
            require(anchor in report, f"missing ABI marker {anchor}")
        if runtime:
            check_startup_guards(report)
            check_parse_surface(disassemble)
            print("PASS: shaded PlaceholderAPI 2.12.3 pin and four exact startup guards; not launched.")
            print("PASS: stock PlaceholderAPI percent parser and owned expansion lifecycle mapped statically.")
            return
    print("PASS: PlaceholderAPI 2.12.3 exact static pin, lifecycle/egress blockers and public parse ABI; not launched.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime", action="store_true", help="inspect the official shaded GitHub release")
    parser.add_argument("archive", type=Path)
    parser.add_argument("java", type=Path)
    parser.add_argument("--profile", type=Path, help="check the config-only plugins directory; requires --runtime")
    args = parser.parse_args()
    if args.profile is not None and not args.runtime:
        parser.error("--profile requires --runtime")
    check(args.archive.absolute(), args.java.resolve(strict=True), args.runtime)
    if args.profile is not None:
        check_profile(args.profile.absolute())
