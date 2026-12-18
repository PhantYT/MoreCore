"""Offline role-independent fixture checks; no plugin classes or network access."""
from pathlib import Path
import subprocess
import sys
import tempfile
import warnings
import zipfile


# Fixed JarFile oracle: reads entry headers, never defines or initializes classes.
JAR_FILE_ORACLE = """
import java.io.DataInputStream;
import java.io.File;
import java.util.jar.JarFile;
import java.util.zip.ZipFile;

class PaperJarFileOracle {
    public static void main(String[] args) throws Exception {
        var runtime = Runtime.Version.parse(args[1]);
        try (var jar = new JarFile(new File(args[0]), false, ZipFile.OPEN_READ, runtime)) {
            for (int i = 2; i < args.length; i++) {
                var name = args[i].replace('.', '/') + ".class";
                var entry = jar.getJarEntry(name);
                var actual = entry.getRealName();
                var version = actual.equals(name) ? "base" : actual.split("/", 4)[2];
                try (var in = new DataInputStream(jar.getInputStream(entry))) {
                    if (in.readInt() != 0xcafebabe) throw new IllegalStateException("class magic");
                    int minor = in.readUnsignedShort();
                    int major = in.readUnsignedShort();
                    System.out.printf("%s,major:%d,minor:%d,entry-version:%s%n", args[i], major, minor, version);
                }
            }
        }
    }
}
"""


HERE = Path(__file__).resolve().parent
VALID = (b"name: LogicNet\nmain: net.acme.LogicNet\nversion: 1.00\napi-version: 1.21\n"
         b"depend: [Vocabulary]\nsoftdepend:\n - Reports\nloadbefore: [After]\n")
OUTPUT = ["name=LogicNet", "main=net.acme.LogicNet", "version=1.00", "api-version=1.21",
          "depend=Vocabulary", "softdepend=Reports", "loadbefore=After"]


def run(library, jdk):
    suffix = ".exe" if sys.platform == "win32" else ""
    tools = jdk / "bin" if jdk else None
    java = str(tools / ("java" + suffix)) if tools else "java"
    javac = str(tools / ("javac" + suffix)) if tools else "javac"
    with tempfile.TemporaryDirectory(prefix="morecore-descriptor-") as directory:
        import os
        root = Path(directory)
        classes = root / "classes"
        classes.mkdir()
        subprocess.run([javac, "--release", "17", "-cp", str(library), "-d", str(classes),
                        str(HERE / "PluginDescriptorInspect.java")], check=True, timeout=30)
        cp = os.pathsep.join(map(str, (classes, library)))
        command = [java, "-cp", cp, "PluginDescriptorInspect"]

        def archive(name, entries, compression=zipfile.ZIP_DEFLATED):
            path = root / f"{name}.jar"
            with warnings.catch_warnings(), zipfile.ZipFile(path, "w", compression) as jar:
                warnings.filterwarnings("ignore", "Duplicate name")
                for entry in entries:
                    jar.writestr(*entry)
            return path

        def expect(path, lines=None, paper=False, entrypoint=False, reason=None, paper_entrypoints=False, target=None,
                   effective=None):
            mode = (["--paper"] if paper else ["--entrypoint"] if entrypoint else
                    ["--paper-entrypoints"] if paper_entrypoints else [])
            if target is not None:
                mode += ["--target-java", str(target)]
            if effective is not None:
                mode += ["--effective-java", str(effective)]
            p = subprocess.run(command + mode + [str(path)], capture_output=True, text=True, timeout=10)
            if lines is None:
                assert p.returncode == 1 and not p.stdout and p.stderr.startswith(
                    "Plugin descriptor refused:"), (path.name, p.stdout, p.stderr, p.returncode)
                assert reason is None or reason in p.stderr, (path.name, p.stderr, reason)
            else:
                assert p.returncode == 0 and not p.stderr and p.stdout.splitlines() == lines, (
                    path.name, p.stdout, p.stderr, p.returncode)

        root_yml = ("plugin.yml", VALID)
        expect(archive("deflated", [root_yml, ("nested/plugin.yml", b"ignored"),
                                    ("net/acme/LogicNet.class", b"not a class")]), OUTPUT)
        expect(archive("stored", [root_yml], zipfile.ZIP_STORED), OUTPUT)
        entry_name = "net/acme/LogicNet.class"
        source = root / "LogicNet.java"
        source.write_text("package net.acme; public final class LogicNet {}", encoding="utf-8")
        class_images = {}
        for release, major in ((8, 52), (17, 61)):
            destination = root / f"target-{release}"
            destination.mkdir()
            subprocess.run([javac, "--release", str(release), "-d", str(destination), str(source)],
                           check=True, timeout=30)
            compiled = (destination / entry_name).read_bytes()
            class_images[release] = compiled
            fixture = archive(f"real-class-release-{release}", [root_yml, (entry_name, compiled),
                              (f"META-INF/versions/21/{entry_name}", b"not inspected")])
            headers = ["base-entrypoint=net.acme.LogicNet", f"classfile-major={major}", "classfile-minor=0"]
            expect(fixture, headers, entrypoint=True)
            expect(fixture, [f"target-java={release}", *headers], entrypoint=True, target=release)
        expect(fixture, entrypoint=True, target=8, reason="classfile-major-above-target-java")
        manifest = ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\r\nMulti-Release: true\r\n\r\n")
        version17 = (f"META-INF/versions/17/{entry_name}", class_images[17])
        base_class = (entry_name, class_images[8])
        multi = archive("multi-release", [root_yml, manifest, base_class, version17,
                        (f"META-INF/versions/11/{entry_name}", class_images[8]),
                        (f"META-INF/versions/017/{entry_name}", b"noncanonical ignored")])
        without_manifest = archive("versioned-without-manifest", [root_yml, base_class, version17])
        for file, release, variant, major in [
            (multi, 8, "base", 52), (multi, 11, "11", 52), (multi, 17, "17", 61),
            (without_manifest, 17, "base", 52),
        ]:
            expect(file, [f"target-java={release}", f"entry-version={variant}", "effective-entrypoint=net.acme.LogicNet",
                          f"classfile-major={major}", "classfile-minor=0"], entrypoint=True, effective=release)
        expect(multi, ["target-java=17", "base-entrypoint=net.acme.LogicNet", "classfile-major=52", "classfile-minor=0"],
               entrypoint=True, target=17)
        expect(archive("multi-duplicate", [root_yml, manifest, base_class, version17, version17]),
               entrypoint=True, effective=17, reason="duplicate-or-invalid-versioned-class")
        expect(archive("multi-missing-base", [root_yml, manifest, version17]),
               entrypoint=True, effective=17, reason="missing-base-main-class")
        expect(archive("multi-duplicate-manifest", [root_yml, manifest, base_class,
                       ("meta-inf/manifest.mf", manifest[1])]), entrypoint=True, effective=17,
               reason="duplicate-or-invalid-manifest")
        expect(archive("multi-large-manifest", [root_yml, base_class,
                       (manifest[0], b"x" * 65_537)]), entrypoint=True, effective=17, reason="manifest-size")
        for arguments in (["--entrypoint", "--target-java", "7", str(fixture)],
                          ["--paper", "--target-java", "17", str(fixture)],
                          ["--entrypoint", "--target-java"]):
            invalid = subprocess.run(command + arguments, capture_output=True, text=True, timeout=10)
            assert invalid.returncode == 2 and not invalid.stdout, (invalid.returncode, invalid.stdout, invalid.stderr)
        for label, files, reason in [
            ("missing-main", [(f"META-INF/versions/21/{entry_name}", compiled)], "missing-base-main-class"),
            ("duplicate-main", [(entry_name, compiled), (entry_name, compiled)], "duplicate-or-invalid-base-main-class"),
            ("short-main", [(entry_name, b"\xca\xfe\xba\xbe")], "truncated-main-class-header"),
            ("wrong-magic", [(entry_name, b"plain data")], "invalid-main-class-magic"),
            ("wrong-major", [(entry_name, bytes.fromhex("cafebabe0000002c"))], "invalid-main-class-major"),
        ]:
            expect(archive(label, [root_yml] + files), entrypoint=True, reason=reason)
        preview = archive("class-preview-header-only", [root_yml, (entry_name, bytes.fromhex("cafebabeffff0041"))])
        expect(preview, ["base-entrypoint=net.acme.LogicNet", "classfile-major=65", "classfile-minor=65535"],
               entrypoint=True)
        expect(preview, entrypoint=True, target=21, reason="preview-classfile-not-supported-by-target-check")
        modern_minor = archive("modern-minor-header-only",
                               [root_yml, (entry_name, bytes.fromhex("cafebabe00010038"))])
        expect(modern_minor, ["base-entrypoint=net.acme.LogicNet", "classfile-major=56", "classfile-minor=1"],
               entrypoint=True)
        expect(modern_minor, entrypoint=True, target=25, reason="invalid-modern-classfile-minor")
        older_minor = archive("older-minor-header-only", [root_yml, (entry_name, bytes.fromhex("cafebabe00010037"))])
        expect(older_minor, ["target-java=25", "base-entrypoint=net.acme.LogicNet", "classfile-major=55",
                             "classfile-minor=1"], entrypoint=True, target=25)
        legacy = VALID.replace(b"api-version: 1.21\n", b"")
        expect(archive("legacy", [("plugin.yml", legacy)]),
               [value if not value.startswith("api-version=") else "api-version=LEGACY" for value in OUTPUT])
        info = VALID + "description: |\n  Описание\n  Вторая строка\nprefix: Example\nauthors: [Developer]\ncontributors: [Team]\nwebsite: https://example.invalid\n".encode()
        expect(archive("info", [("plugin.yml", info)]), OUTPUT)
        for flag in (b"true", b"false"):
            expect(archive(f"folia-declaration-{flag.decode('ascii')}",
                           [("plugin.yml", VALID + b"folia-supported: " + flag + b"\n")]), OUTPUT)
        libraries = VALID + b"libraries: [org.postgresql:postgresql:42.7.3,io.netty:netty-all:4.1.110.Final]\n"
        expect(archive("fixed-libraries", [("plugin.yml", libraries)]),
               OUTPUT + ["libraries=org.postgresql:postgresql:42.7.3,io.netty:netty-all:4.1.110.Final"])
        commands = b"""commands:
  ping:
    description: Ping fixture
    usage: /<command>
    aliases: [probe, echo-test]
    permission: example.ping
    permission-message: Not available
  list-fixture:
    aliases: lf
  noop: {}
  bare:
"""
        expect(archive("commands-with-inert-metadata", [("plugin.yml", VALID + commands)]), OUTPUT)
        permissions = b"""permissions:
  example.*:
    description: Grouped fixture permission
    default: op
    children:
      example.use: true
      example.debug: false
  example.use:
    default: true
  example.debug:
    default: false
  example.guest:
    default: not op
  example.bundle:
    children: [example.use, example.debug]
"""
        expect(archive("permissions-with-inert-metadata",
                       [("plugin.yml", VALID + b"default-permission: not op\n" + permissions)]), OUTPUT)
        zip_cases = [
            ("nested-only", [("nested/plugin.yml", VALID)]),
            ("duplicate-descriptor", [root_yml, root_yml]),
            ("paper-only", [("paper-plugin.yml", VALID)]),
            ("dual", [root_yml, ("paper-plugin.yml", VALID)]),
            ("invalid-utf8", [("plugin.yml", b"\xff")]),
            ("large-descriptor", [("plugin.yml", b"x" * 65_537)]),
            ("large-entry-count", [root_yml] + [(f"entries/{i}", b"") for i in range(4096)]),
        ]
        for name, entries in zip_cases:
            expect(archive(name, entries))
        yaml_cases = [
            ("duplicate-command-label", VALID + b"commands: {Echo: {}, echo: {}}\n"),
            ("alias-collides-with-command", VALID + b"commands: {probe: {}, ping: {aliases: PROBE}}\n"),
            ("nonliteral-alias", VALID + b"commands: {ping: {aliases: [on]}}\n"),
            ("invalid-command-field", VALID + b"commands: {ping: {executor: Callback}}\n"),
            ("overlong-command-alias-list", VALID + b"commands: {ping: {aliases: [" +
             b",".join(f"a{i}".encode() for i in range(17)) + b"]}}\n"),
            ("bare-label-collides-with-alias", VALID + b"commands:\n  ping:\n  other: {aliases: PING}\n"),
            ("explicit-null-command", VALID + b"commands: {ping: null}\n"),
            ("tagged-empty-command", VALID + b"commands: {ping: !!null ''}\n"),
            ("quoted-empty-command", VALID + b"commands: {ping: ''}\n"),
            ("plugin-default-coerced-boolean", VALID + b"default-permission: yes\n"),
            ("plugin-default-nested-object", VALID + b"default-permission: {default: op}\n"),
            ("plugin-default-unsupported", VALID + b"default-permission: moderator\n"),
            ("duplicate-permission-name", VALID + b"permissions: {Example.Use: {}, example.use: {}}\n"),
            ("duplicate-child-permission-list", VALID +
                b"permissions: {example.*: {children: [Example.Use, example.use]}}\n"),
            ("nonliteral-child-permission-list", VALID +
                b"permissions: {example.*: {children: [yes]}}\n"),
            ("structured-child-permission-list", VALID +
                b"permissions: {example.*: {children: [{example.use: true}]}}\n"),
            ("overlong-child-permission-list", VALID + b"permissions: {example.*: {children: [" +
                b",".join(f"example.p{i}".encode() for i in range(33)) + b"]}}\n"),
            ("duplicate-child-permission", VALID +
                b"permissions: {example.*: {children: {Example.Use: true, example.use: false}}}\n"),
            ("nonliteral-permission-default", VALID + b"permissions: {example.use: {default: yes}}\n"),
            ("unknown-permission-default", VALID + b"permissions: {example.use: {default: admin}}\n"),
            ("nonliteral-child-permission", VALID + b"permissions: {example.*: {children: {example.use: on}}}\n"),
            ("overlong-child-permission-map", VALID + b"permissions: {example.*: {children: {" +
                b",".join(f"example.p{i}: true".encode() for i in range(33)) + b"}}}\n"),
            ("duplicate-key", VALID + b"main: net.acme.Other\n"),
            ("boolean-name", VALID.replace(b"LogicNet\nmain", b"yes\nmain", 1)),
            ("boolean-depend", VALID.replace(b"[Vocabulary]", b"[on]")),
            ("null-depend", VALID.replace(b"[Vocabulary]", b"[null]")),
            ("collection-alias", VALID.replace(b"[Vocabulary]", b"&x [Vocabulary]").replace(b"[After]", b"*x")),
            ("scalar-anchor", VALID.replace(b"name: LogicNet", b"name: &x LogicNet")),
            ("custom-tag", VALID.replace(b"LogicNet\nmain", b"!!java.lang.String LogicNet\nmain", 1)),
            ("multiple-documents", VALID + b"---\nname: Other\n"),
            ("mutable-library", VALID + b"libraries: [org.example:test:1.0-SNAPSHOT]\n"),
            ("dynamic-library", VALID + b"libraries: [org.example:test:LATEST]\n"),
            ("snapshot-timestamp", VALID + b"libraries: [org.example:test:1.0-20260101.123456-3]\n"),
            ("extra-library-field", VALID + b"libraries: [org.example:test:jar:1.0]\n"),
            ("library-range", VALID + b"libraries: ['org.example:test:[1.0,2.0)']\n"),
            ("library-path", VALID + b"libraries: [org.example:../bad:1.0]\n"),
            ("library-duplicate", VALID + b"libraries: [org.example:test:1.0,org.example:Test:2.0]\n"),
            ("scalar-depend", VALID.replace(b"[Vocabulary]", b"Vocabulary")),
            ("folia-coerced-boolean", VALID + b"folia-supported: yes\n"),
            ("folia-quoted-boolean", VALID + b"folia-supported: 'true'\n"),
            ("folia-nested-object", VALID + b"folia-supported: {enabled: true}\n"),
            ("duplicate-depend", VALID.replace(b"[Vocabulary]", b"[Vocabulary,vocabulary]")),
            ("unqualified-main", VALID.replace(b"net.acme.LogicNet", b"LogicNet")),
            ("null-api-version", VALID.replace(b"api-version: 1.21", b"api-version: null")),
            ("bad-information-type", VALID + b"description: [wrong]\n"),
            ("bad-contributors-type", VALID + b"contributors: [on]\n"),
            ("overlong-prefix", VALID + b"prefix: " + b"x" * 129 + b"\n"),
            ("multiline-prefix", VALID + b"prefix: |\n  first\n  second\n"),
            ("large-contributors", VALID + b"contributors: [" + b"person," * 32 + b"person]\n"),
        ]
        for name, yaml in yaml_cases:
            expect(archive(name, [("plugin.yml", yaml)]))
        bad_zip = root / "not-zip.jar"
        bad_zip.write_bytes(b"not a zip")
        expect(bad_zip)
        modern = VALID[:VALID.index(b"depend:")] + b"""bootstrapper: net.acme.Init
loader: net.acme.Loader
dependencies:
  bootstrap:
    Network: {load: BEFORE, required: true, join-classpath: false}
  server:
    Network: {load: AFTER, required: false}
    Optional: {load: OMIT, required: false, join-classpath: false}
    Default: {}
"""
        report = ["format=paper-report", "legacy-descriptor-present=false", *OUTPUT[:4],
                  "bootstrapper=net.acme.Init", "loader=net.acme.Loader",
                  "dependency.bootstrap=Network,load:BEFORE,required:true,join-classpath:false",
                  "dependency.server=Default,load:UNSPECIFIED,required:true,join-classpath:true",
                  "dependency.server=Network,load:AFTER,required:false,join-classpath:true",
                  "dependency.server=Optional,load:OMIT,required:false,join-classpath:false"]
        expect(archive("paper-report", [("paper-plugin.yml", modern), ("net/acme/Init.class", b"not a class")]),
               report, paper=True)
        expect(archive("dual-report", [("plugin.yml", b"not parsed"), ("paper-plugin.yml", modern)]),
               [report[0], "legacy-descriptor-present=true", *report[2:]], paper=True)
        role_classes = [(entry_name, compiled)]
        for role in ("Init", "Loader"):
            java_source = root / f"{role}.java"
            java_source.write_text(f"package net.acme; public final class {role} {{}}", encoding="utf-8")
            subprocess.run([javac, "--release", "17", "-d", str(destination), str(java_source)],
                           check=True, timeout=30)
            class_path = f"net/acme/{role}.class"
            role_classes.append((class_path, (destination / class_path).read_bytes()))
        paper_yml = ("paper-plugin.yml", modern)
        paper_headers = ["format=paper-base-entrypoints", "main=net.acme.LogicNet,major:61,minor:0",
                         "bootstrapper=net.acme.Init,major:61,minor:0", "loader=net.acme.Loader,major:61,minor:0"]
        all_paper = archive("paper-all-base-classes", [paper_yml] + role_classes)
        expect(all_paper, paper_headers, paper_entrypoints=True)
        expect(all_paper, [paper_headers[0], "target-java=17", *paper_headers[1:]], paper_entrypoints=True, target=17)
        effective_paper = archive("paper-multi-release", [paper_yml, manifest, base_class, version17, *role_classes[1:]])
        expect(effective_paper, ["format=paper-effective-entrypoints", "target-java=17", paper_headers[1] + ",entry-version:17",
                                paper_headers[2] + ",entry-version:base", paper_headers[3] + ",entry-version:base"],
               paper_entrypoints=True, effective=17)
        mixed = ("paper-plugin.yml", VALID[:VALID.index(b"depend:")] + b"loader: net.acme.Loader\n")
        expect(archive("paper-late-loader-too-new", [mixed, (entry_name, class_images[8]), role_classes[2]]),
               paper_entrypoints=True, target=8, reason="loader: classfile-major-above-target-java")
        expect(archive("paper-dual-base-classes", [("plugin.yml", b"not parsed"), paper_yml] + role_classes),
               paper_headers, paper_entrypoints=True)
        paper_minimal = ("paper-plugin.yml", VALID[:VALID.index(b"depend:")])
        expect(archive("paper-main-only", [paper_minimal, role_classes[0]]),
               paper_headers[:2], paper_entrypoints=True)
        expect(archive("paper-bootstrap-duplicate", [paper_yml, role_classes[1]] + role_classes),
               paper_entrypoints=True, reason="bootstrapper: duplicate-or-invalid-base-main-class")
        expect(archive("paper-loader-absent", [paper_yml] + role_classes[:2]), paper_entrypoints=True,
               reason="loader: missing-base-main-class")
        expect(archive("paper-loader-bad-header", [paper_yml] + role_classes[:2] +
                       [("net/acme/Loader.class", b"bad class")]), paper_entrypoints=True,
               reason="loader: invalid-main-class-magic")
        # Differing eligible releases per role, including an inactive manifest
        # and a noncanonical numeric directory JDK JarFile must ignore.
        names = ["net.acme.LogicNet", "net.acme.Init", "net.acme.Loader"]
        roles = ["main", "bootstrapper", "loader"]
        oracle = root / "PaperJarFileOracle.java"
        oracle.write_text(JAR_FILE_ORACLE, encoding="utf-8")
        subprocess.run([javac, "--release", "17", "-d", str(classes), str(oracle)],
                       check=True, timeout=30)
        versioned = [(f"META-INF/versions/{release}/{path}", data) for release, (path, data) in
                     zip(("17", "18", "19"), role_classes)]
        noncanonical = (f"META-INF/versions/019/{entry_name}", b"must be ignored")
        no_multirelease = (manifest[0], b"Manifest-Version: 1.0\r\nMulti-Release: false\r\n\r\n")
        for enabled, manifest_entry in [(True, manifest), (False, no_multirelease)]:
            fixture = archive(f"paper-jarfile-oracle-{enabled}",
                              [paper_yml, manifest_entry, *role_classes, *versioned, noncanonical])
            for release in (17, 18, 19, 21):
                selected = subprocess.run([java, "-cp", str(classes), "PaperJarFileOracle",
                                           str(fixture), str(release), *names],
                                          check=True, capture_output=True, text=True, timeout=10)
                lines = selected.stdout.splitlines()
                assert len(lines) == len(roles), selected.stdout
                expect(fixture, ["format=paper-effective-entrypoints", f"target-java={release}",
                                 *(f"{role}={line}" for role, line in zip(roles, lines))],
                       paper_entrypoints=True, effective=release)
        paper_cases = [
            ("paper-absent-root", [root_yml]),
            ("paper-duplicate-root", [("paper-plugin.yml", modern), ("paper-plugin.yml", modern)]),
            ("paper-wrong-phase", [("paper-plugin.yml", modern.replace(b"  bootstrap:", b"  init:"))]),
            ("paper-legacy-fields", [("paper-plugin.yml", modern + b"depend: [Legacy]\n")]),
            ("paper-boolean-coercion", [("paper-plugin.yml", modern.replace(b"required: true", b"required: yes"))]),
            ("paper-invalid-order", [("paper-plugin.yml", modern.replace(b"load: BEFORE", b"load: STARTUP"))]),
            ("paper-self-dependency", [("paper-plugin.yml", modern.replace(b"    Default:", b"    LogicNet:"))]),
            ("paper-case-collision", [("paper-plugin.yml", modern.replace(b"    Default:", b"    network:"))]),
            ("paper-bad-loader", [("paper-plugin.yml", modern.replace(b"net.acme.Loader", b"Unqualified"))]),
        ]
        for name, entries in paper_cases:
            expect(archive(name, entries), paper=True)
        print(f"Plugin descriptor inspector: {55 + len(zip_cases) + len(yaml_cases) + len(paper_cases) + 1} offline cases passed")


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        raise SystemExit("usage: test-inspector.py <trusted-snakeyaml-2.6.jar> [JDK-home]")
    run(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve() if len(sys.argv) == 3 else None)
