"""Repatch exact official Paper 1.21.11 build 133 offline, without starting Minecraft.

Provide the PaperMC Fill build 133 distribution, its pinned Mojang server
JAR and trusted JDK 25. Linux user/network namespaces are required; there is
no fallback to an attached network. The temporary products are not retained.
Paperclip mode: https://docs.papermc.io/paper/reference/system-properties/#paperclippatchonly
"""

import argparse
import hashlib
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import tempfile
import zipfile


PAPER = "2b1e11c038d4ea44d7932c3bbd00c41b120f7e5b7824dd008fdc4dd18e5e8db1"
MOJANG = "f83b8e093865806f931c7e34aae41b177d4c076335263dd124c75d6d65dd1726"
PATCHED = "266aa45b40bb0d27f10d22a148f878bb0b6f3ed7789dbc1a55fb849abe41bd3a"
PATCHED_PATH = "versions/1.21.11/paper-1.21.11.jar"


def verified_bytes(source, expected, limit, *, exact_size=None, copy_to=None):
    fd = os.open(source, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    with os.fdopen(fd, "rb") as stream:
        metadata = os.fstat(stream.fileno())
        size = metadata.st_size
        if not stat.S_ISREG(metadata.st_mode) or not 1 <= size <= limit:
            raise ValueError(f"{source.name}: not a bounded regular file")
        if exact_size is not None and size != exact_size:
            raise ValueError(f"{source.name}: official size mismatch")
        digest = hashlib.sha256()
        unread = size
        while unread:
            block = stream.read(min(unread, 1024 * 1024))
            if not block:
                raise ValueError(f"{source.name}: shortened while reading")
            digest.update(block)
            if copy_to is not None:
                copy_to.write(block)
            unread -= len(block)
        if stream.read(1) or digest.hexdigest() != expected:
            raise ValueError(f"{source.name}: digest mismatch")


def library_pins(server):
    with zipfile.ZipFile(server) as archive:
        entry = archive.getinfo("META-INF/libraries.list")
        if not 1 <= entry.file_size <= 65536:
            raise ValueError("invalid bounded Paper library inventory")
        lines = archive.read(entry).decode("ascii").splitlines()
    result = {}
    for line in lines:
        digest, _, text = line.split("\t")
        path = PurePosixPath(text)
        if (not re.fullmatch(r"[a-f0-9]{64}", digest)
                or not re.fullmatch(r"[a-zA-Z0-9._+/-]+[.]jar", text)
                or path.is_absolute() or ".." in path.parts or path.as_posix() != text or path in result):
            raise ValueError("invalid official library inventory entry")
        result[path] = digest
    if len(result) != 114:
        raise ValueError("unexpected official library count")
    return result


def verify_outputs(work, pins):
    if {entry.name for entry in work.iterdir()} != {"paper.jar", "cache", "versions", "libraries"}:
        raise ValueError("unexpected Paperclip output; expected patch-only working files")
    if any((work / folder).is_symlink() for folder in ("cache", "versions", "libraries")):
        raise ValueError("unexpected symbolic link in Paperclip outputs")
    outputs = {}
    base = work / "libraries"
    for parent, directories, files in os.walk(base, followlinks=False):
        for name in directories:
            if (Path(parent) / name).is_symlink():
                raise ValueError("unexpected symbolic link in Paperclip libraries")
        for name in files:
            path = Path(parent) / name
            outputs[path.relative_to(base)] = path
    if outputs.keys() != pins.keys():
        raise ValueError("observed library inventory does not match the official bundle")
    for path, digest in pins.items():
        verified_bytes(outputs[path], digest, 64 * 1024 * 1024)
    if (work / "versions/1.21.11").is_symlink():
        raise ValueError("unexpected symbolic link in Paperclip version directory")
    verified_bytes(work / PATCHED_PATH, PATCHED, 64 * 1024 * 1024)


# Direct API surfaces needed by the first native compatibility probes.
BUKKIT_LINKS = {
    "org.bukkit.craftbukkit.CraftServer": "org.bukkit.Server",
    "org.bukkit.craftbukkit.CraftWorld": "org.bukkit.World",
    "org.bukkit.craftbukkit.block.data.CraftBlockData": "org.bukkit.block.data.BlockData",
}


def verify_bukkit_links(work, javap, env):
    # javap reads the pinned bytecode only. Neither Minecraft nor any class
    # initializer runs, and this does not prove runtime/plugin compatibility.
    result = subprocess.run(
        [str(javap), "-classpath", str(work / PATCHED_PATH), *BUKKIT_LINKS],
        cwd=work, env=env, stdin=subprocess.DEVNULL, capture_output=True,
        encoding="utf-8", check=True, timeout=30,
    )
    for name, interface in BUKKIT_LINKS.items():
        pattern = rf"^public (?:[a-z]+ )*class {re.escape(name)}(?: extends [^\n]+?)? implements ([^{{\n]+){{"
        declarations = re.findall(pattern, result.stdout, re.MULTILINE)
        if len(declarations) != 1 or interface not in {
                item.strip() for item in declarations[0].split(",")}:
            raise ValueError(f"{name}: expected Bukkit declaration of {interface}")



PAPER_API_PATH = (
    "libraries/io/papermc/paper/paper-api/1.21.11-R0.1-SNAPSHOT/"
    "paper-api-1.21.11-R0.1-SNAPSHOT.jar"
)
BLOCK_DATA_METHODS = {
    "getMaterial": {"()Lorg/bukkit/Material;"},
    "getAsString": {"()Ljava/lang/String;", "(Z)Ljava/lang/String;"},
}


def verify_block_data_descriptors(output, owner, abstract):
    pattern = (
        r"^  public " + ("abstract " if abstract else r"(?:final )?")
        + r"[^\n()]+ (\w+)\([^\n()]*\);\n    descriptor: (\S+)$"
    )
    methods = {}
    for method, descriptor in re.findall(pattern, output, re.MULTILINE):
        methods.setdefault(method, []).append(descriptor)
    for method, expected in BLOCK_DATA_METHODS.items():
        found = methods.get(method, [])
        if len(found) != len(expected) or set(found) != expected:
            raise ValueError(f"{owner}.{method}: expected exact public JVM descriptors")


def verify_block_data_link(work, javap, env):
    targets = [
        (PAPER_API_PATH, "org.bukkit.block.data.BlockData", True),
        (PATCHED_PATH, "org.bukkit.craftbukkit.block.data.CraftBlockData", False),
    ]
    for path, name, abstract in targets:
        result = subprocess.run(
            [str(javap), "-s", "-classpath", str(work / path), name],
            cwd=work, env=env, stdin=subprocess.DEVNULL, capture_output=True,
            encoding="utf-8", check=True, timeout=30,
        )
        verify_block_data_descriptors(result.stdout, name, abstract)


# Validate actual JVM type resolution without running any Paper/Bukkit initializer.
LINK_PROBE = """class BukkitLinkProbe {
    public static void main(String[] args) throws Exception {
        var apiPath = java.nio.file.Path.of(args[0]).toRealPath();
        var implPath = java.nio.file.Path.of(args[1]).toRealPath();
        var libraryPaths = args[2].split(java.util.regex.Pattern.quote(java.io.File.pathSeparator));
        var libraries = new java.net.URL[libraryPaths.length];
        for (int i = 0; i < libraries.length; i++) {
            libraries[i] = java.nio.file.Path.of(libraryPaths[i]).toUri().toURL();
        }
        if (args.length <= 3 || args.length % 2 == 0) throw new IllegalArgumentException();
        try (var apiLoader = new java.net.URLClassLoader(libraries, ClassLoader.getPlatformClassLoader());
             var implLoader = new java.net.URLClassLoader(
                 new java.net.URL[] {implPath.toUri().toURL()}, apiLoader)) {
            for (int i = 3; i < args.length; i += 2) {
                try {
                    Class.forName(args[i], false, apiLoader);
                    throw new IllegalStateException("API loader unexpectedly resolved " + args[i]);
                } catch (ClassNotFoundException expected) {
                    // Implementations belong exclusively to the child loader.
                }
                var implementation = Class.forName(args[i], false, implLoader);
                var api = Class.forName(args[i + 1], false, apiLoader);
                var inheritedApi = Class.forName(args[i + 1], false, implLoader);
                var actualImpl = java.nio.file.Path.of(
                    implementation.getProtectionDomain().getCodeSource().getLocation().toURI()).toRealPath();
                var actualApi = java.nio.file.Path.of(
                    api.getProtectionDomain().getCodeSource().getLocation().toURI()).toRealPath();
                if (implementation.getClassLoader() != implLoader || api.getClassLoader() != apiLoader ||
                        inheritedApi != api || !actualImpl.equals(implPath) || !actualApi.equals(apiPath) ||
                        !api.isInterface() || !api.isAssignableFrom(implementation)) {
                    throw new IllegalStateException("Pinned artifact linkage mismatch: " + args[i]);
                }
            }
        }
        System.out.println("JVM linked " + (args.length - 3) / 2 + " pinned Bukkit implementation types without initialization.");
        System.out.println("Parent API and child implementation loaders preserve one Bukkit type identity.");
    }
}
"""


def verify_jvm_type_linkage(work, unshare, java, env, pins):
    source = work / "BukkitLinkProbe.java"
    source.write_text(LINK_PROBE, encoding="utf-8")
    classpath = os.pathsep.join(str(work / "libraries" / path) for path in sorted(pins))
    links = [name for pair in BUKKIT_LINKS.items() for name in pair]
    result = subprocess.run(
        [unshare, "-Urn", str(java), "-Xmx384M", "-Xverify:all", "--class-path", str(work),
         str(source), str(work / PAPER_API_PATH), str(work / PATCHED_PATH), classpath, *links],
        cwd=work, env=env, stdin=subprocess.DEVNULL, capture_output=True,
        encoding="utf-8", timeout=45,
    )
    if result.returncode or result.stdout.strip() != (
            f"JVM linked {len(BUKKIT_LINKS)} pinned Bukkit implementation types without initialization.\n"
            "Parent API and child implementation loaders preserve one Bukkit type identity."):
        raise ValueError(f"offline JVM type linkage refused: {result.stderr.strip()[:500]}")


def verify(paper, mojang, jdk):
    unshare = shutil.which("unshare", path=os.defpath)
    if unshare is None:
        raise ValueError("Linux user and network namespace support is required")
    java = (jdk / "bin/java").resolve(strict=True)
    javap = (jdk / "bin/javap").resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="morecore-paper133-patch-") as directory:
        work = Path(directory)
        cache = work / "cache"
        cache.mkdir()
        server = work / "paper.jar"
        with server.open("xb") as snapshot:
            verified_bytes(paper, PAPER, 54844192, exact_size=54844192, copy_to=snapshot)
        with (cache / "mojang_1.21.11.jar").open("xb") as snapshot:
            verified_bytes(mojang, MOJANG, 56327581, exact_size=56327581, copy_to=snapshot)
        pins = library_pins(server)
        env = {"PATH": os.defpath, "LANG": "C", "HOME": str(work), "TMPDIR": str(work)}
        # Do not accept the EULA or launch the server. No user-provided JVM
        # options, plugins, configs, or network peers enter this directory.
        subprocess.run(
            [unshare, "-Urn", str(java), "-Xmx512M", "-Dpaperclip.patchonly=true", "-jar", str(server)],
            cwd=work, env=env, stdin=subprocess.DEVNULL, check=True, timeout=90,
        )
        verify_outputs(work, pins)
        verify_bukkit_links(work, javap, env)
        verify_block_data_link(work, javap, env)
        verify_jvm_type_linkage(work, unshare, java, env, pins)
    return len(pins)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("paper_distribution", "mojang_server", "jdk"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    try:
        count = verify(args.paper_distribution, args.mojang_server, args.jdk)
    except (OSError, ValueError, UnicodeError, KeyError, zipfile.BadZipFile, subprocess.SubprocessError) as error:
        parser.exit(1, f"Official Paper patch-only verification refused: {error}\n")
    print(f"Official Paper 1.21.11 build 133: offline patch and {count} library hashes verified.")
    print("Verified 3 CraftBukkit/Bukkit interface declarations in patched bytecode.")
    print("Verified 3 matching BlockData JVM descriptors in pinned API and implementation.")
    print(f"JVM linked {len(BUKKIT_LINKS)} pinned Bukkit implementation types without initialization.")
    print("Parent API and child implementation loaders preserve one Bukkit type identity.")
    print(f"Patched server SHA-256: {PATCHED}")
    print("Minecraft was not started; EULA was not accepted.")


if __name__ == "__main__":
    main()
