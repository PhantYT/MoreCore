"""Feed actual Paper inspector reports to the scoped offline MoreCore command."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile


HERE = Path(__file__).resolve().parent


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
    if len(sys.argv) not in (3, 4):
        raise SystemExit("usage: test-paper-plan.py <morecore> <trusted-snakeyaml-2.6.jar> [JDK-home]")
    run(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(),
        Path(sys.argv[3]).resolve() if len(sys.argv) == 4 else None)
