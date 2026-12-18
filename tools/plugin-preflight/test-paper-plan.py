"""Feed actual Paper inspector reports to the scoped offline MoreCore command."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile


HERE = Path(__file__).resolve().parent


def check_owned_phase_archives(root, java, javac, plan, java_release):
    for owner in ("Provider", "Consumer"):
        phase_class = root / "PhasePlugin.java"
        phase_classes = root / (owner + "-owned-classes")
        phase_classes.mkdir()
        phase_class.write_text(
            "package owned; import java.nio.charset.StandardCharsets; public final class PhasePlugin {"
            + f'private static final String OWNER = "{owner}";'
            + """private boolean loaded, enabled, failed, finished;
            public interface Contract { String owner(); }
            public static final class Service implements Contract {
              public Service() {}
              public String owner() { return OWNER; }
            }
            public static String contextService() {
              var services = java.util.ServiceLoader.load(Contract.class).iterator();
              if (!services.hasNext()) return "unavailable";
              var service = services.next();
              if (services.hasNext() || service.getClass().getClassLoader() != PhasePlugin.class.getClassLoader())
                throw new AssertionError("foreign or duplicate fixture provider");
              return service.owner();
            }
            public PhasePlugin() throws Exception { scoped(); }
            private void scoped() throws Exception {
              var own = getClass().getClassLoader();
              if (Thread.currentThread().getContextClassLoader() != own)
                  throw new AssertionError("wrong fixture context");
              if (!OWNER.equals(contextService())) throw new AssertionError("service not discovered");
              try (var in = own.getResourceAsStream("owned/phase.txt")) {
                if (in == null || !OWNER.equals(new String(in.readAllBytes(), StandardCharsets.UTF_8)))
                    throw new AssertionError("wrong private resource");
              }
            }
            public String load(boolean f) throws Exception {
              scoped(); if (loaded) throw new AssertionError("loaded twice");
              loaded = true; return OWNER + ":load";
            }
            public String enable(boolean f) throws Exception {
              scoped(); if (!loaded || enabled || finished) throw new AssertionError("bad enable");
              if (f) {
                failed = true;
                throw new IllegalStateException("owned "
                    + ("Provider".equals(OWNER) ? "postworld" : "startup") + " failure");
              }
              enabled = true; return OWNER + ":enable";
            }
            public String abort(boolean f) throws Exception {
              scoped(); if (!failed || enabled || finished) throw new AssertionError("bad abort");
              finished = true;
              if (f) throw new IllegalStateException("owned abort failure");
              return OWNER + ":abort";
            }
            public String statusCommand(String sender, String argument) throws Exception {
              scoped(); if (!enabled || finished) throw new AssertionError("command outside enabled lifetime");
              if (!sender.equals("operator") && !sender.equals("console"))
                throw new AssertionError("denied invocation entered fixture");
              if (argument.equals("fail")) throw new IllegalStateException("owned command failed");
              if (!argument.equals("summary") && !argument.equals("detail"))
                throw new AssertionError("invalid invocation entered fixture");
              return OWNER + ":status:" + sender + ":" + argument;
            }
            public String disable(boolean f) throws Exception {
              scoped(); if (!enabled || finished) throw new AssertionError("bad disable");
              finished = true;
              if (f) throw new IllegalStateException("owned disable failure");
              return OWNER + ":disable";
            }
            }""")
        subprocess.run([javac, "--release", java_release, "-proc:none", "-d", str(phase_classes), str(phase_class)],
                       check=True, timeout=10)
        with zipfile.ZipFile(root / (owner.lower() + "-owned.jar"), "w") as archive_file:
            archive_file.write(phase_classes / "owned/PhasePlugin.class", "owned/PhasePlugin.class")
            for nested in ("Contract", "Service"):
                name = f"owned/PhasePlugin${nested}.class"
                archive_file.write(phase_classes / name, name)
            archive_file.writestr("META-INF/services/owned.PhasePlugin$Contract",
                                  "owned.PhasePlugin$Service\n")
            archive_file.writestr("owned/phase.txt", owner)
    callbacks = [java, str(HERE / "J0OwnedPaperPhaseArchives.java")]
    positive = subprocess.run(callbacks + ["success"] + plan, cwd=root, capture_output=True, timeout=10)
    assert positive.returncode == 0 and not positive.stderr, positive.stderr
    assert positive.stdout.decode().splitlines() == plan + [
        "commands-dispatched", "nested-archive-scope-restored", "command-denial-usage-and-failure-contained", "commands-revoked",
        "disable:Provider", "disable:Consumer", "archives-closed"]
    negative = subprocess.run(callbacks + ["consumer-fails"] + plan, cwd=root, capture_output=True, timeout=10)
    assert negative.returncode == 0 and not negative.stderr, negative.stderr
    assert negative.stdout.decode().splitlines() == plan[:4] + [
        "startup:Consumer:failed", "commands-withheld", "abort:Consumer", "archives-closed"]
    for mode, abort in [("provider-fails", "abort:Provider"),
                        ("provider-abort-fails", "abort:Provider:failed")]:
        postworld_failure = subprocess.run(callbacks + [mode] + plan, cwd=root,
                                           capture_output=True, timeout=10)
        assert postworld_failure.returncode == 0 and not postworld_failure.stderr, postworld_failure.stderr
        assert postworld_failure.stdout.decode().splitlines() == plan[:-1] + [
            "postworld:Provider:failed", "commands-withheld", abort, "disable:Consumer", "archives-closed"]
    double_cleanup = subprocess.run(callbacks + ["both-cleanups-fail"] + plan, cwd=root,
                                    capture_output=True, timeout=10)
    assert double_cleanup.returncode == 0 and not double_cleanup.stderr, double_cleanup.stderr
    assert double_cleanup.stdout.decode().splitlines() == plan[:-1] + [
        "postworld:Provider:failed", "commands-withheld", "abort:Provider:failed",
        "disable:Consumer:failed", "archives-closed"]
    print("Owned phase commands: dispatched after both enables, withheld on failure, revoked before disable")
    print("Owned host dispatch: authorized sender and argument passed; denial, usage and callback failure isolated")
    print("Owned nested archive scope: both directions restore outer and host loaders after success and failure")
    print("Owned phase rollback: both cleanup failures suppressed in order; both archives closed")
    malformed = subprocess.run(callbacks + ["success"] + plan[:-1], cwd=root, capture_output=True, timeout=10)
    assert malformed.returncode != 0 and not malformed.stdout
    assert b"before opening either archive" in malformed.stderr


def run(binary, yaml, jdk):
    suffix = ".exe" if os.name == "nt" else ""
    tools = jdk / "bin" if jdk else None
    java = str(tools / ("java" + suffix)) if tools else "java"
    javac = str(tools / ("javac" + suffix)) if tools else "javac"
    with tempfile.TemporaryDirectory(prefix="morecore-paper-plan-") as directory:
        root = Path(directory)
        classes = root / "classes"
        classes.mkdir()
        subprocess.run([javac, "--release", "17", "-cp", str(yaml), "-d", str(classes),
                        str(HERE / "PluginDescriptorInspect.java")], check=True, timeout=30)
        cp = os.pathsep.join(map(str, (classes, yaml)))

        def report(name, body="", dual=False, legacy=False):
            jar = root / f"{name}.jar"
            with zipfile.ZipFile(jar, "w", zipfile.ZIP_DEFLATED) as z:
                z.writestr("plugin.yml" if legacy else "paper-plugin.yml",
                           f"name: {name}\nmain: net.acme.Entry$Inner\n"
                           "version: 1.00\napi-version: 01.021.004\n" + body)
                if dual:
                    z.writestr("plugin.yml", "name: ignored")
            command = [java, "-cp", cp, "PluginDescriptorInspect"] + ([] if legacy else ["--paper"])
            p = subprocess.run(command + [str(jar)], capture_output=True, check=True, timeout=10)
            file = root / f"{name}.txt"
            file.write_bytes(p.stdout)
            return file

        def execute(files, expected=None, mode="paper-plan"):
            p = subprocess.run([str(binary), mode, *map(str, files)], cwd=root,
                               capture_output=True, text=True, timeout=10)
            if expected is None:
                assert p.returncode != 0 and not p.stdout and p.stderr, (p.returncode, p.stdout, p.stderr)
            else:
                assert p.returncode == 0 and p.stdout.splitlines() == expected and not p.stderr, (
                    p.returncode, p.stdout, p.stderr)
            assert not (root / "eula.txt").exists()
            return p

        a = report("A", "bootstrapper: net.acme.Boot\ndependencies:\n"
                   "  bootstrap:\n    B: {load: BEFORE, required: true, join-classpath: false}\n"
                   "  server:\n    B: {load: AFTER, required: true, join-classpath: true}\n"
                   "    Optional: {load: OMIT, required: false, join-classpath: false}\n")
        b = report("B", "bootstrapper: net.acme.OtherBoot\n")
        expected = ["Offline Paper order (metadata only; no plugins loaded):",
                    "Bootstrap:", "B", "A", "Server:", "A", "B",
                    "Optional dependency absent (Server): A -> Optional",
                    "Declared classpath (Bootstrap): A -> B = false",
                    "Declared classpath (Server): A -> B = true",
                    "Declared classpath (Server): A -> Optional = false"]
        execute([b, a], expected)
        if jdk:
            def bridge(*arguments):
                return subprocess.run([str(binary), "bridge-preflight", *map(str, arguments)],
                                      cwd=root, capture_output=True, text=True, timeout=10)

            good = bridge("--paper", jdk, b, a)
            assert good.returncode == 0 and not good.stderr, (good.stdout, good.stderr)
            assert good.stdout.splitlines()[0] == "Bridge preparation only: runtime not enabled."
            assert good.stdout.splitlines()[-len(expected):] == expected
            legacy = report("Classic", legacy=True)
            plain = bridge(jdk, legacy)
            assert plain.returncode == 0 and not plain.stderr, (plain.stdout, plain.stderr)
            for args in [(jdk, a, b), ("--paper", jdk, legacy), ("--paper", jdk, a, legacy),
                         ("--paper", jdk, "--dot", a)]:
                refused = bridge(*args)
                assert refused.returncode != 0 and not refused.stdout and refused.stderr, args
            assert not (root / "eula.txt").exists()
            owned = root / "checked-classes"
            owned.mkdir()
            for role in ("Entry", "Boot", "Loader", "Other"):
                src = root / f"{role}.java"
                constructor = f"private {role}() {{}}" if role != "Entry" else "private Entry(int n) {}"
                src.write_text(f"package fixture; public final class {role} {{ {constructor} "
                               "static { if (System.nanoTime() != 0L) throw new AssertionError(\"entry initialized\"); } }\n")
                subprocess.run([javac, "--release", "25", "-proc:none", "-d", str(owned), str(src)],
                               check=True, timeout=10)
            archive = root / "checked.jar"
            def checked_report(omit=None, multi_release=False, broken_effective=False, variants=False,
                               modern_minor=False, wrong_base=False, wrong_effective=False, truncated=False,
                               phase_variant=None, shadow=None, main_variant=None):
                with zipfile.ZipFile(archive, "w") as z:
                    z.writestr("paper-plugin.yml", "name: OwnedCheck\nmain: fixture.Entry\n"
                               "version: 1\napi-version: 1.21.11\nbootstrapper: fixture.Boot\nloader: fixture.Loader\n")
                    for role in ("Entry", "Boot", "Loader"):
                        if role != omit:
                            entry = f"fixture/{role}.class"
                            if role == "Boot" and wrong_base:
                                z.write(owned / "fixture/Other.class", entry)
                            elif role == "Boot" and truncated:
                                z.writestr(entry, (owned / entry).read_bytes()[:8])
                            elif role == "Boot" and phase_variant is not None:
                                z.write(phase_variant / entry, entry)
                            elif role == "Entry" and main_variant is not None:
                                z.write(main_variant / entry, entry)
                            else:
                                z.write(owned / entry, entry)
                    if shadow is not None:
                        z.writestr(shadow, b"this fixture only tests the reserved entry name")
                    if multi_release:
                        z.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nMulti-Release: true\n\n")
                    if variants:
                        source = (owned / "fixture/Entry.class").read_bytes()
                        older = source[:6] + (65).to_bytes(2, "big") + source[8:]
                        z.writestr("META-INF/versions/21/fixture/Entry.class", older)
                        selected = source[:4] + b"\x00\x01" + source[6:] if modern_minor else source
                        if wrong_effective:
                            selected = (owned / "fixture/Other.class").read_bytes()
                        z.writestr("META-INF/versions/25/fixture/Entry.class", b"BAD" if broken_effective else selected)
                        z.writestr("META-INF/versions/26/fixture/Entry.class", b"not examined")

                return subprocess.run([java, "-cp", cp, "PluginDescriptorInspect", "--paper-checked", str(archive)],
                                      capture_output=True, timeout=10)
            # Separately compiled symbols are intentionally not a pinned Paper API.
            # Only symbolic ancestry is asserted; archive classes are never defined.
            role_classes = root / "role-classes"
            role_classes.mkdir()
            pretend_api = root / "PluginLoader.java"
            pretend_api.write_text("package io.papermc.paper.plugin.loader; public interface PluginLoader {}")
            owned_roles = root / "Loader.java"
            owned_roles.write_text("package fixture; interface Extra {} interface Mid "
                                   "extends io.papermc.paper.plugin.loader.PluginLoader {} "
                                   "class Parent implements Mid, Extra {} public final class Loader extends Parent { "
                                   "static { if (System.nanoTime() != 0L) throw new AssertionError(\"entry initialized\"); } }")
            subprocess.run([javac, "--release", "25", "-proc:none", "-d", str(role_classes),
                            str(pretend_api), str(owned_roles)], check=True, timeout=10)
            def ancestry(included):
                with zipfile.ZipFile(archive, "w") as z:
                    z.writestr("paper-plugin.yml", "name: OwnedRoles\nmain: fixture.Entry\n"
                               "version: 1\napi-version: 1.21.11\nloader: fixture.Loader\n")
                    z.write(owned / "fixture/Entry.class", "fixture/Entry.class")
                    for name in included:
                        z.write(role_classes / ("fixture/" + name + ".class"), "fixture/" + name + ".class")
                result = subprocess.run([java, "-cp", cp, "PluginDescriptorInspect", "--paper-role-ancestry",
                                         str(archive)], capture_output=True, timeout=10)
                assert result.returncode == 0 and not result.stderr, result.stderr
                assert b"main=incompatible-local" in result.stdout, result.stdout
                return result.stdout
            assert b"loader=symbolic-match\n" in ancestry(("Loader", "Parent", "Mid", "Extra"))
            assert b"loader=symbolic-match-with-external-edges" in ancestry(("Loader", "Parent", "Mid"))
            assert b"loader=unresolved-external" in ancestry(("Loader", "Mid", "Extra"))
            bukkit_classes = root / "bukkit-role-classes"
            bukkit_classes.mkdir()
            api_source = root / "JavaPlugin.java"
            api_source.write_text("package org.bukkit.plugin.java; public class JavaPlugin {}")
            bukkit_source = root / "BukkitEntry.java"
            bukkit_source.write_text("package fixture; class BukkitParent extends org.bukkit.plugin.java.JavaPlugin {} "
                                      "public final class BukkitEntry extends BukkitParent { "
                                      "static { if (System.nanoTime() != 0L) throw new AssertionError(); } }")
            subprocess.run([javac, "--release", "25", "-proc:none", "-d", str(bukkit_classes),
                            str(api_source), str(bukkit_source)], check=True, timeout=10)
            def bukkit_ancestry(main_name, paths, shadow=None, paper=False):
                with zipfile.ZipFile(archive, "w") as z:
                    z.writestr("plugin.yml", f"name: OwnedBukkit\nmain: fixture.{main_name}\nversion: 1\n")
                    if paper:
                        z.writestr("paper-plugin.yml", "name: StubPaper\n")
                    if shadow is not None:
                        if shadow.startswith("META-INF/"):
                            z.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nMulti-Release: true\n\n")
                        z.writestr(shadow, b"simulated API shadow; must not be opened")
                    for source_dir, name in paths:
                        entry_name = f"fixture/{name}.class"
                        z.write(source_dir / entry_name, entry_name)
                return subprocess.run([java, "-cp", cp, "PluginDescriptorInspect", "--bukkit-role-ancestry",
                                       str(archive)], capture_output=True, timeout=10)
            matching_paths = [(bukkit_classes, "BukkitEntry"), (bukkit_classes, "BukkitParent")]
            for mode, paths, status in [
                ("BukkitEntry", matching_paths, "symbolic-match"),
                ("BukkitEntry", matching_paths[:1], "unresolved-external"),
                ("Entry", [(owned, "Entry")], "incompatible-local"),
            ]:
                result = bukkit_ancestry(mode, paths)
                assert result.returncode == 0 and not result.stderr, result.stderr
                assert result.stdout.decode().splitlines() == ["format=bukkit-symbolic-ancestry", "main=" + status]
            anchor = "org/bukkit/plugin/java/JavaPlugin.class"
            for shadow in (anchor, "META-INF/versions/25/" + anchor):
                result = bukkit_ancestry("BukkitEntry", matching_paths, shadow=shadow)
                assert result.returncode != 0 and not result.stdout and b"archive-defines-bukkit-api-role" in result.stderr
            result = bukkit_ancestry("BukkitEntry", matching_paths, paper=True)
            assert result.returncode != 0 and not result.stdout and b"paper-descriptor-requires-report-mode" in result.stderr
            print("Offline Bukkit ancestry: local match, unresolved dependency and mismatch distinguished; API shadows refused")
            def lifecycle_report(name, load="", dependency=""):
                with zipfile.ZipFile(archive, "w") as z:
                    z.writestr("paper-plugin.yml", f"name: {name}\nmain: fixture.Entry\n"
                               "version: 1\napi-version: 1.21.11\n" + load + dependency)
                    z.write(owned / "fixture/Entry.class", "fixture/Entry.class")
                result = subprocess.run([java, "-cp", cp, "PluginDescriptorInspect", "--paper-lifecycle",
                                         str(archive)], capture_output=True, timeout=10)
                return result
            provider = lifecycle_report("Provider", "load: POSTWORLD\n")
            default = lifecycle_report("ZZDefault")
            consumer = lifecycle_report("Consumer", "load: STARTUP\n",
                                        "dependencies:\n  server:\n    Provider:\n      load: BEFORE\n")
            lifecycle_paths = []
            for name, result in [("Provider", provider), ("ZZDefault", default), ("Consumer", consumer)]:
                assert result.returncode == 0 and not result.stderr, result.stderr
                path = root / (name + "-lifecycle.txt")
                path.write_bytes(result.stdout)
                lifecycle_paths.append(path)
            assert b"enable-phase=POSTWORLD" in default.stdout
            assert b"enable-phase=STARTUP" in consumer.stdout
            lifecycle = bridge("--paper-lifecycle", jdk, *reversed(lifecycle_paths))
            assert lifecycle.returncode == 0 and not lifecycle.stderr, lifecycle.stderr
            assert ("Server:\nProvider\nConsumer\nZZDefault\n"
                    "Enable phases (offline prediction only):\nSTARTUP:\nConsumer\n"
                    "POSTWORLD:\nProvider\nZZDefault\n") in lifecycle.stdout, lifecycle.stdout
            assert "Construction edge is not an enable guarantee: Provider (POSTWORLD) -> Consumer (STARTUP)" in lifecycle.stdout
            assert bridge("--paper-checked", jdk, *lifecycle_paths).returncode != 0
            assert bridge("--paper-lifecycle", jdk, lifecycle_paths[2]).returncode != 0
            two = bridge("--paper-lifecycle", jdk, lifecycle_paths[2], lifecycle_paths[0])
            assert two.returncode == 0 and not two.stderr, two.stderr
            plan_lines = two.stdout.splitlines()
            server_at = plan_lines.index("Server:")
            phase_at = plan_lines.index("Enable phases (offline prediction only):")
            startup_at = plan_lines.index("STARTUP:", phase_at)
            postworld_at = plan_lines.index("POSTWORLD:", startup_at)
            diagnostic_at = next(i for i, line in enumerate(plan_lines) if line.startswith(
                "Construction edge is not an enable guarantee:"))
            actual_server = plan_lines[server_at + 1:phase_at]
            startup = plan_lines[startup_at + 1:postworld_at]
            postworld = plan_lines[postworld_at + 1:diagnostic_at]
            # No class names or paths are extracted from the planner. Its fixed
            # owned fixture IDs are turned into tokens only, not loaded.
            plan = ([f"construct:{name}" for name in actual_server]
                    + [f"load:{name}" for name in actual_server]
                    + [f"startup:{name}" for name in startup]
                    + [f"postworld:{name}" for name in postworld])
            rehearsal = [java, str(HERE / "J0OwnedPaperEnablePlan.java")]
            enacted = subprocess.run(rehearsal + plan, capture_output=True, timeout=10)
            assert enacted.returncode == 0 and not enacted.stderr, enacted.stderr
            assert enacted.stdout.decode().splitlines() == plan
            for malformed in [plan[:-1], plan[:-2] + plan[-2:][::-1], plan + [plan[-1]],
                              plan[:-1] + ["postworld:Unowned"]]:
                refused = subprocess.run(rehearsal + malformed, capture_output=True, timeout=10)
                assert refused.returncode != 0 and not refused.stdout
                assert b"before any callback" in refused.stderr

            check_owned_phase_archives(root, java, javac, plan, "25")
            wrong_load = lifecycle_report("WrongLoad", "load: EARLY\n")
            assert wrong_load.returncode != 0 and not wrong_load.stdout
            lifecycle_paths[0].write_bytes(provider.stdout.replace(b"enable-phase=POSTWORLD\n", b""))
            refused = bridge("--paper-lifecycle", jdk, *lifecycle_paths)
            assert refused.returncode != 0 and not refused.stdout
            checked = checked_report()
            assert checked.returncode == 0 and not checked.stderr, checked.stderr
            checked_path = root / "checked.txt"
            checked_path.write_bytes(checked.stdout)
            good = bridge("--paper-checked", jdk, checked_path)
            assert good.returncode == 0 and not good.stderr, (good.stdout, good.stderr)
            assert good.stdout.splitlines()[-4:] == ["Bootstrap:", "OwnedCheck", "Server:", "OwnedCheck"]
            assert "OwnedCheck main fixture.Entry -> fixture/Entry.class (major 69, minor 0)" in good.stdout
            assert "OwnedCheck bootstrapper fixture.Boot -> fixture/Boot.class (major 69, minor 0)" in good.stdout
            assert "OwnedCheck loader fixture.Loader -> fixture/Loader.class (major 69, minor 0)" in good.stdout
            assert "Checked Paper entrypoints" not in plain.stdout

            for args in [("--paper", jdk, checked_path), ("--paper-checked", jdk, a),
                         ("--paper-checked", jdk, checked_path, a)]:
                refused = bridge(*args)
                assert refused.returncode != 0 and not refused.stdout and refused.stderr, args
            for needle, replacement in [(b"checked.main=fixture.Entry", b"checked.main=fixture.Boot"),
                                        (b"major:69", b"major:70"), (b"minor:0", b"minor:65535"),
                                        (b"minor:0", b"minor:1")]:
                checked_path.write_bytes(checked.stdout.replace(needle, replacement, 1))
                refused = bridge("--paper-checked", jdk, checked_path)
                assert refused.returncode != 0 and not refused.stdout and refused.stderr
            for bad, reason in [(checked_report(wrong_base=True), b"bootstrapper: checked-class-name-mismatch"),
                                (checked_report(truncated=True), b"bootstrapper: invalid-checked-classfile"),
                                (checked_report(multi_release=True, variants=True, wrong_effective=True),
                                 b"main: checked-class-name-mismatch")]:
                assert bad.returncode != 0 and not bad.stdout and reason in bad.stderr, (reason, bad.stderr)
            boot = root / "Boot.java"
            for variant, reason in [
                ("public interface Boot {}", b"bootstrapper: checked-phase-class-not-concrete"),
                ("public abstract class Boot {}", b"bootstrapper: checked-phase-class-not-concrete"),
                ("public final class Boot { private Boot(int arg) {} }",
                 b"bootstrapper: checked-phase-class-missing-no-arg-constructor"),
            ]:
                variant_dir = root / "phase-variant"
                variant_dir.mkdir(exist_ok=True)
                boot.write_text("package fixture; " + variant)
                subprocess.run([javac, "--release", "25", "-proc:none", "-d", str(variant_dir), str(boot)],
                               check=True, timeout=10)
                bad = checked_report(phase_variant=variant_dir)
                assert bad.returncode != 0 and not bad.stdout and reason in bad.stderr, (reason, bad.stderr)
            main_variant = root / "main-shape"
            main_variant.mkdir()
            main_source = root / "Entry.java"
            for variant in ("public interface Entry {}", "public abstract class Entry {}"):
                main_source.write_text("package fixture; " + variant)
                subprocess.run([javac, "--release", "25", "-proc:none", "-d", str(main_variant), str(main_source)],
                               check=True, timeout=10)
                bad = checked_report(main_variant=main_variant)
                assert bad.returncode != 0 and not bad.stdout and b"main: checked-main-class-not-concrete" in bad.stderr
                assert checked_report().returncode == 0, "concrete main with a parameterized constructor regressed"
            print("Offline Paper checked main: interface and abstract class refused; concrete main accepted")
            loader_anchor = "io/papermc/paper/plugin/loader/PluginLoader.class"
            bootstrap_anchor = "io/papermc/paper/plugin/bootstrap/PluginBootstrap.class"
            for api_entry, mr_flag in [
                (loader_anchor, False),
                ("META-INF/versions/25/" + bootstrap_anchor, True),
                ("org/bukkit/plugin/java/JavaPlugin.class", False),
            ]:
                bad = checked_report(multi_release=mr_flag, shadow=api_entry)
                assert bad.returncode != 0 and not bad.stdout and b"archive-defines-paper-api-role" in bad.stderr
            # A versioned entry is outside the selected namespace without the manifest/ceiling.
            for api_entry, mr_flag in [
                ("META-INF/versions/25/" + bootstrap_anchor, False),
                ("META-INF/versions/26/" + bootstrap_anchor, True),
            ]:
                outside = checked_report(multi_release=mr_flag, shadow=api_entry)
                assert outside.returncode == 0 and not outside.stderr, outside.stderr
            bad_minor = checked_report(multi_release=True, variants=True, modern_minor=True)
            assert bad_minor.returncode != 0 and not bad_minor.stdout
            assert b"main: invalid-modern-classfile-minor" in bad_minor.stderr
            mr = checked_report(multi_release=True, variants=True)
            assert mr.returncode == 0 and not mr.stderr, mr.stderr
            assert b"checked.main=fixture.Entry,major:69,minor:0,entry-version:25" in mr.stdout
            assert b"checked.loader=fixture.Loader,major:69,minor:0,entry-version:base" in mr.stdout
            checked_path.write_bytes(mr.stdout)
            viewed = bridge("--paper-checked", jdk, checked_path)
            assert viewed.returncode == 0, viewed.stderr
            assert "OwnedCheck main fixture.Entry -> META-INF/versions/25/fixture/Entry.class (major 69, minor 0)" in viewed.stdout
            assert "OwnedCheck loader fixture.Loader -> fixture/Loader.class (major 69, minor 0)" in viewed.stdout
            checked_path.write_bytes(mr.stdout.replace(b"entry-version:25", b"entry-version:26"))
            assert bridge("--paper-checked", jdk, checked_path).returncode != 0
            checked_path.write_bytes(checked.stdout.replace(b",entry-version:base", b""))
            assert bridge("--paper-checked", jdk, checked_path).returncode == 0
            unmarked = checked_report(variants=True, broken_effective=True)
            assert unmarked.returncode == 0 and b"checked.main=fixture.Entry,major:69,minor:0,entry-version:base" in unmarked.stdout
            for malformed in [checked_report(omit="Loader"),
                              checked_report(multi_release=True, variants=True, broken_effective=True)]:
                assert malformed.returncode != 0 and not malformed.stdout and malformed.stderr


        execute(["--target-api", "1.21.11", b, a], expected)
        execute(["--target-api", "1.21.4", b, a], expected)
        assert "newer than target API 1.21.3" in execute(["--target-api", "1.21.3", b, a]).stderr
        for bad in ["LEGACY", "1.21.999.0", "1.+21", "1"]:
            execute(["--target-api", bad, b, a])
        execute(["--target-api", "1.21", "--target-api", "1.21", b, a])
        execute(["--explain", "--target-api", "1.21.4", b, a], expected + [
            "Ordering constraint (Bootstrap): B -> A (declared by A for B, required: true)",
            "Ordering constraint (Server): A -> B (declared by A for B, required: true)",
        ])
        execute(["--explain", "--explain", b, a])
        execute(["--dot", "--target-api", "1.21.4", b, a], [
            "digraph paper_order {",
            "  rankdir=LR;",
            "  subgraph cluster_Bootstrap {",
            '    label="Bootstrap";',
            '    "Bootstrap:B" [label="B"];',
            '    "Bootstrap:A" [label="A"];',
            "  }",
            "  subgraph cluster_Server {",
            '    label="Server";',
            '    "Server:A" [label="A"];',
            '    "Server:B" [label="B"];',
            "  }",
            '  "Bootstrap:B" -> "Bootstrap:A" [label="required: A"];',
            '  "Server:A" -> "Server:B" [label="required: A"];',
            "}",
        ])
        execute(["--dot", "--explain", b, a])
        windows = root / "windows.txt"
        windows.write_bytes(a.read_bytes().replace(b"\r\n", b"\n").replace(b"\n", b"\r\n"))
        execute([windows, b], expected)
        b = report("B", "loader: net.acme.LoaderOnly\n")
        assert "MissingRequired" in execute([a, b]).stderr
        execute([a, b], mode="plugin-plan")
        execute([report("Legacy", legacy=True)])
        execute([report("Dual", dual=True)])
        execute([report("Broken", "dependencies:\n  bootstrap:\n    C: {}\n")])
        for phase in ("bootstrap", "server"):
            def cycle_plugin(name, other):
                bootstrapper = "bootstrapper: net.acme.CycleBoot\n" if phase == "bootstrap" else ""
                return report(name, bootstrapper + f"dependencies:\n  {phase}:\n"
                              f"    {other}: {{load: BEFORE, required: true}}\n")

            first = cycle_plugin("CycleFirst", "CycleSecond")
            second = cycle_plugin("CycleSecond", "CycleThird")
            third = cycle_plugin("CycleThird", "CycleFirst")
            waiter = cycle_plugin("CycleWaiter", "CycleFirst")
            failure = execute([waiter, third, first, second]).stderr
            assert f'OrderingCycle {{ phase: {phase.title()}, path: ["CycleFirst", "CycleThird", "CycleSecond", "CycleFirst"] }}' in failure
            assert "CycleWaiter" not in failure
            execute(["--dot", waiter, third, first, second])
        invalid = root / "malformed.txt"
        invalid.write_bytes(a.read_bytes().replace(b"required:true", b"required:YES"))
        execute([b, invalid])
        invalid.write_bytes(b"X" * 16385)
        execute([b, invalid])
        print("Offline Paper plan: real reports, both phases and fail-closed controls passed")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--owned-phase-contract-only":
        tools = Path(sys.argv[2]).resolve() / "bin"
        suffix = ".exe" if os.name == "nt" else ""
        with tempfile.TemporaryDirectory(prefix="morecore-owned-phase-") as directory:
            check_owned_phase_archives(
                Path(directory), str(tools / ("java" + suffix)), str(tools / ("javac" + suffix)),
                ["construct:Provider", "construct:Consumer", "load:Provider", "load:Consumer",
                 "startup:Consumer", "postworld:Provider"], "17",
            )
        raise SystemExit(0)
    if len(sys.argv) not in (3, 4):
        raise SystemExit("usage: test-paper-plan.py <morecore> <trusted-snakeyaml-2.6.jar> [JDK-home]")
    run(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(),
        Path(sys.argv[3]).resolve() if len(sys.argv) == 4 else None)
