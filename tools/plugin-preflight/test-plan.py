"""Exercise the actual Java inspector -> offline MoreCore plan boundary."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile


HERE = Path(__file__).resolve().parent
EXPECTED = [
    "Offline order (metadata only; no plugins loaded):",
    "Reports", "Vocabulary", "LogicNet", "After",
    "Optional dependency absent: LogicNet -> AbsentSoft",
]


def run(binary, yaml, jdk):
    suffix = ".exe" if os.name == "nt" else ""
    tools = jdk / "bin" if jdk else None
    java = str(tools / ("java" + suffix)) if tools else "java"
    javac = str(tools / ("javac" + suffix)) if tools else "javac"
    with tempfile.TemporaryDirectory(prefix="morecore-plugin-plan-") as directory:
        root = Path(directory)
        classes = root / "classes"
        classes.mkdir()
        subprocess.run([javac, "--release", "17", "-cp", str(yaml), "-d", str(classes),
                        str(HERE / "PluginDescriptorInspect.java")], check=True, timeout=30)
        cp = os.pathsep.join(map(str, (classes, yaml)))

        def export(name, deps=b"", api=b"api-version: 01.021.004\n"):
            jar = root / f"{name}.jar"
            with zipfile.ZipFile(jar, "w", zipfile.ZIP_DEFLATED) as z:
                z.writestr("plugin.yml", f"name: {name}\nmain: net.acme.Logic$Inner\n"
                           "version: 1.00\n".encode() + api + deps)
            p = subprocess.run([java, "-cp", cp, "PluginDescriptorInspect", str(jar)],
                               capture_output=True, check=True, timeout=10)
            file = root / f"{name}.txt"
            file.write_bytes(p.stdout)
            return file

        def execute(files, expected=None):
            p = subprocess.run([str(binary), "plugin-plan", *map(str, files)], cwd=root,
                               capture_output=True, text=True, timeout=10)
            if expected is None:
                assert p.returncode != 0 and not p.stdout and p.stderr, (p.returncode, p.stdout, p.stderr)
            else:
                assert p.returncode == 0 and p.stdout.splitlines() == expected and not p.stderr, (
                    p.returncode, p.stdout, p.stderr)
            assert not (root / "eula.txt").exists()
            assert not (root / "server.properties").exists()
            return p

        logic = export("LogicNet", b"depend: [Vocabulary]\nsoftdepend: [Reports,AbsentSoft]\nloadbefore: [After]\n")
        vocabulary, reports, after = export("Vocabulary"), export("Reports"), export("After")
        inputs = [after, vocabulary, logic, reports]
        execute(inputs, EXPECTED)
        execute(["--target-api", "1.21.4", *inputs], EXPECTED)
        execute(["--target-api", "1.21.11", *inputs], EXPECTED)
        assert "newer than target API 1.21.3" in execute(["--target-api", "1.21.3", *inputs]).stderr
        for bad in ["LEGACY", "1.21.999.0", "1.+21", "1"]:
            execute(["--target-api", bad, *inputs])
        execute(["--explain", *inputs], EXPECTED + [
            "Ordering constraint: LogicNet -> After (loadbefore: After)",
            "Ordering constraint: Reports -> LogicNet (softdepend: Reports)",
            "Ordering constraint: Vocabulary -> LogicNet (depend: Vocabulary)",
        ])
        windows = root / "windows.txt"
        windows.write_bytes(logic.read_bytes().replace(b"\r\n", b"\n").replace(b"\n", b"\r\n"))
        execute([after, vocabulary, windows, reports], EXPECTED)
        assert "MissingRequired" in execute([logic, reports, after]).stderr
        assert "AmbiguousIdentity" in execute(inputs + [logic]).stderr
        cycle_first, cycle_second = export("First", b"softdepend: [Second]\n"), export("Second", b"softdepend: [First]\n")
        assert 'OrderingCycle(["First", "Second", "First"])' in execute([cycle_first, cycle_second]).stderr
        hard_a = export("HardA", b"depend: [HardB]\n")
        hard_b = export("HardB", b"depend: [HardC]\n")
        hard_c = export("HardC", b"depend: [HardA]\n")
        hard_waiter = export("HardWaiter", b"depend: [HardA]\n")
        error = execute([hard_waiter, hard_b, hard_c, hard_a]).stderr
        assert 'RequiredCycle(["HardA", "HardC", "HardB", "HardA"])' in error and "HardWaiter" not in error
        for data in [b"\xff", logic.read_bytes().rstrip(), b"X" * 16385, b"\xff\xfeN\x00",
                     logic.read_bytes().replace(b"loadbefore=After", b"loadbefore=After,")]:
            broken = root / "broken.txt"
            broken.write_bytes(data)
            execute(inputs + [broken])
        execute(inputs + [root / "absent.txt"])
        execute(inputs + [root])
        provider = export("Provider", b"provides: [Compat,Other]\n")
        hard = export("Hard", b"depend: [Compat,Other]\n")
        soft = export("Soft", b"softdepend: [Other,compat]\n")
        execute([soft, hard, provider], [
            EXPECTED[0], "Provider", "Hard", "Soft", "Optional dependency absent: Soft -> compat",
        ])
        execute(["--explain", soft, hard, provider], [
            EXPECTED[0], "Provider", "Hard", "Soft", "Optional dependency absent: Soft -> compat",
            "Ordering constraint: Provider -> Hard (depend: Compat)",
            "Ordering constraint: Provider -> Hard (depend: Other)",
            "Ordering constraint: Provider -> Soft (softdepend: Other)",
        ])
        assert "AmbiguousAlias" in execute([provider, export("Compat")]).stderr
        assert "AmbiguousAlias" in execute([provider, export("Competing", b"provides: [cOmPaT]\n")]).stderr
        assert "MissingRequired" in execute([provider, export("WrongCase", b"depend: [compat]\n")]).stderr
        self_alias = export("Loop", b"provides: [SelfAlias]\ndepend: [SelfAlias]\n")
        assert "SelfReference" in execute([self_alias]).stderr
        before_alias = export("BeforeAlias", b"loadbefore: [Compat]\n")
        assert "UnsupportedAliasOrdering" in execute([provider, before_alias]).stderr
        early = export("ZEarly", b"provides: [BootAlias]\nload: STARTUP\n")
        late = export("BLate", b"depend: [BootAlias]\nload: POSTWORLD\n")
        distinct = export("AIndependent")
        execute([distinct, late, early], [EXPECTED[0], "STARTUP:", "ZEarly", "POSTWORLD:", "AIndependent", "BLate"])
        execute(["--dot", "--target-api", "1.21.4", distinct, late, early], [
            "digraph plugin_order {",
            "  rankdir=LR;",
            "  subgraph cluster_STARTUP {",
            '    label="STARTUP";',
            '    "ZEarly";',
            "  }",
            "  subgraph cluster_POSTWORLD {",
            '    label="POSTWORLD";',
            '    "AIndependent";',
            '    "BLate";',
            "  }",
            '  "ZEarly" -> "BLate" [label="depend: BootAlias"];',
            "}",
        ])
        execute(["--dot", "--explain", distinct])
        execute(["--dot", "--library-versions", distinct])
        execute(["--dot", cycle_first, cycle_second])
        opposite = export("EarlyBad", b"softdepend: [BLate]\nload: STARTUP\n")
        assert "ReversePhaseEdge" in execute([early, late, opposite]).stderr
        opposite = export("WrongBefore", b"loadbefore: [ZEarly]\n")
        assert "ReversePhaseEdge" in execute([early, opposite]).stderr
        legacy = export("LegacyInfo", b"description: Metadata only\nwebsite: https://example.invalid\n", b"")
        execute([legacy, distinct], [EXPECTED[0], "AIndependent", "LegacyInfo",
                                    "Legacy descriptor (API not declared): LegacyInfo"])
        needs = export("DependsLib", b"provides: [SomeAlias]\nload: STARTUP\nlibraries: [org.postgresql:postgresql:42.7.3,io.netty:netty-all:4.1.110.Final]\n")
        execute([needs, distinct], [EXPECTED[0], "STARTUP:", "DependsLib", "POSTWORLD:", "AIndependent",
                                   "Unresolved library: DependsLib -> io.netty:netty-all:4.1.110.Final",
                                   "Unresolved library: DependsLib -> org.postgresql:postgresql:42.7.3"])
        execute(["--target-api", "1.21", legacy], [EXPECTED[0], "LegacyInfo",
                "Legacy descriptor (API not declared): LegacyInfo"])
        version_a = export("FirstVersion", b"libraries: [org.example:shared:1.0,org.example:equal:9.0]\n")
        version_b = export("OtherVersion", b"libraries: [org.example:shared:2.0,org.example:equal:9.0]\n")
        version_c = export("SameVersion", b"libraries: [org.example:shared:1.0]\n")
        declarations = [version_c, version_b, version_a]
        regular = subprocess.run([str(binary), "plugin-plan", *map(str, declarations)], cwd=root,
                                 capture_output=True, check=True, text=True, timeout=10)
        execute(["--library-versions", "--target-api", "1.21.4", *declarations], regular.stdout.splitlines() + [
            "Different declared library versions: org.example:shared -> 1.0 (FirstVersion, SameVersion); 2.0 (OtherVersion)",
        ])
        broken = root / "forged-library.txt"
        broken.write_bytes(legacy.read_bytes() + b"libraries=org.example:test:1.0-SNAPSHOT\n")
        execute([needs, broken])
        paper_jar = root / "Modern.jar"
        with zipfile.ZipFile(paper_jar, "w", zipfile.ZIP_DEFLATED) as z:
            z.writestr("paper-plugin.yml", "name: Modern\nmain: net.acme.Main\nversion: 1.00\n"
                       "api-version: 1.21\ndependencies:\n  server:\n    Other: {load: AFTER}\n")
        p = subprocess.run([java, "-cp", cp, "PluginDescriptorInspect", "--paper", str(paper_jar)],
                           capture_output=True, check=True, timeout=10)
        paper_receipt = root / "modern.txt"
        assert p.stdout.startswith(b"format=paper-report")
        paper_receipt.write_bytes(p.stdout)
        execute([paper_receipt, distinct])
        print("Offline plugin plan: Paper report refused by legacy planner")
        print("Offline plugin plan: fixed library declarations stay unresolved")
        print("Offline plugin plan: informational descriptor fields and legacy status passed")
        if jdk:
            source = root / "Main.java"
            source.write_text("package owned; public final class Main {}\n")
            compiled = root / "owned-class"
            subprocess.run([javac, "-proc:none", "--release", "25", "-d", str(compiled), str(source)],
                           check=True, timeout=30)
            archive = root / "checked-bukkit.jar"
            entry = "owned/Main.class"
            def inspect_checked(write_class=True):
                with zipfile.ZipFile(archive, "w") as z:
                    z.writestr("plugin.yml", "name: OwnedClassic\nmain: owned.Main\nversion: 1\napi-version: 1.21.11\n")
                    if write_class:
                        z.write(compiled / entry, entry)
                return subprocess.run([java, "-cp", cp, "PluginDescriptorInspect", "--bukkit-checked", str(archive)],
                                      capture_output=True, timeout=10)
            checked = inspect_checked()
            assert checked.returncode == 0 and not checked.stderr, checked.stderr
            assert b"checked.main=owned.Main,major:69,minor:0,entry-version:base" in checked.stdout
            checked_file = root / "checked-bukkit.txt"
            def bridge(*args):
                return subprocess.run([str(binary), "bridge-preflight", *map(str, args)], cwd=root,
                                      capture_output=True, text=True, timeout=10)
            checked_file.write_bytes(checked.stdout)
            accepted = bridge("--bukkit-checked", jdk, checked_file)
            assert accepted.returncode == 0 and not accepted.stderr, (accepted.stdout, accepted.stderr)
            assert "Bukkit main headers checked in supplied Java 25 reports." in accepted.stdout
            assert accepted.stdout.splitlines()[-1] == "OwnedClassic"
            plain = export("PlainClassic")
            for args in [(jdk, checked_file), ("--paper-checked", jdk, checked_file),
                         ("--bukkit-checked", jdk, plain), ("--bukkit-checked", jdk, checked_file, plain)]:
                refused = bridge(*args)
                assert refused.returncode != 0 and not refused.stdout
            for needle, substitute in [(b"checked.main=owned.Main", b"checked.main=owned.Other"),
                                       (b"major:69", b"major:70"), (b"minor:0", b"minor:1"),
                                       (b"entry-version:base", b"entry-version:26")]:
                checked_file.write_bytes(checked.stdout.replace(needle, substitute))
                refused = bridge("--bukkit-checked", jdk, checked_file)
                assert refused.returncode != 0 and not refused.stdout
            missing = inspect_checked(write_class=False)
            assert missing.returncode != 0 and not missing.stdout and b"missing-base-main-class" in missing.stderr

        print("Offline plugin plan: phase partition and reverse-edge rejection passed")
        print("Offline plugin plan: exact alias resolution and rejection controls passed")
        print("Offline plugin plan: Java exports, two newline formats and rejection controls passed")


if __name__ == "__main__":
    if len(sys.argv) not in (3, 4):
        raise SystemExit("usage: test-plan.py <morecore> <trusted-snakeyaml-2.6.jar> [JDK-home]")
    run(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(),
        Path(sys.argv[3]).resolve() if len(sys.argv) == 4 else None)
