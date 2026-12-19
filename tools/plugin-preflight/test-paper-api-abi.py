"""Offline MoreCore bootstrap ABI gate. No JVM classloading or plugin execution."""
import argparse
import ast
from contextlib import ExitStack
import hashlib
import io
import re
import struct
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
import zipfile

PAPER_BUILD = "1.21.11-R0.1-20261212.192922-92"
PAPER_SHA256 = "c577b181c11a8674310e56c92a91e31c010b7f04c9bd10b91c3be18374401070"
PUBLIC, PROTECTED, STATIC, FINAL, ABSTRACT = 1, 4, 8, 16, 1024

LOADER = "io/papermc/paper/plugin/provider/classloader/ConfiguredPluginClassLoader"
JAVA_PLUGIN = "org/bukkit/plugin/java/JavaPlugin"
PLUGIN = "org/bukkit/plugin/Plugin"
MANAGER = "io/papermc/paper/plugin/lifecycle/event/LifecycleEventManager"


def methods(data, *, linkage=False, fields=None):
    src = io.BytesIO(data)

    def read(n):
        raw = src.read(n)
        if len(raw) != n:
            raise ValueError("truncated classfile")
        return raw

    def u2():
        return int.from_bytes(read(2), "big")

    magic, minor, major = read(4), u2(), u2()
    if magic != b"\xca\xfe\xba\xbe" or minor != 0 or not (45 <= major <= 65 if linkage else major == 65):
        raise ValueError("not a non-preview Java 21 classfile")
    count = u2()
    cp = {}
    classes = {}
    i = 1
    while i < count:
        tag = read(1)[0]
        if tag == 1:
            cp[i] = read(u2())
        elif tag == 7:
            classes[i] = u2()
        elif tag in (5, 6):
            read(8)
            i += 1
        else:
            read({3: 4, 4: 4, 7: 2, 8: 2, 9: 4, 10: 4, 11: 4, 12: 4,
                  15: 3, 16: 2, 17: 4, 18: 4, 19: 2, 20: 2}[tag])
        i += 1
    _, own, parent = u2(), u2(), u2()
    bases = ([parent] if parent else []) + [u2() for _ in range(u2())]
    if linkage:
        ancestry = tuple(cp[classes[index]].decode("ascii") for index in bases)
    result = {}
    for members_are_methods in (False, True):
        for _ in range(u2()):
            flags, name, desc = u2(), cp[u2()], cp[u2()]
            if members_are_methods:
                result[name, desc] = flags
            signatures = []
            for _ in range(u2()):
                attribute, length = struct.unpack(">HI", read(6))
                body = read(length)
                if not members_are_methods and fields is not None and cp[attribute] == b"Signature":
                    signatures.append(cp[int.from_bytes(body, "big")] if length == 2 else None)
            if not members_are_methods and fields is not None:
                fields[name, desc] = flags, tuple(signatures)
    if linkage:
        return cp[classes[own]].decode("ascii"), ancestry, result
    return result


SPEC = {
    "org/bukkit/Bukkit": [
        ("getUnsafe", "()Lorg/bukkit/UnsafeValues;", PUBLIC | STATIC),
        ("setServer", "(Lorg/bukkit/Server;)V", PUBLIC | STATIC),
    ],
    "org/bukkit/Server": [
        ("getUnsafe", "()Lorg/bukkit/UnsafeValues;", PUBLIC),
        ("getPluginCommand", "(Ljava/lang/String;)Lorg/bukkit/command/PluginCommand;", PUBLIC),
        ("getServicesManager", "()Lorg/bukkit/plugin/ServicesManager;", PUBLIC),
    ],
    "org/bukkit/UnsafeValues": [
        ("createPluginLifecycleEventManager",
         f"(L{JAVA_PLUGIN};Ljava/util/function/BooleanSupplier;)L{MANAGER};", PUBLIC),
    ],
    LOADER: [
        ("init", f"(L{JAVA_PLUGIN};)V", PUBLIC),
        ("getPlugin", f"()L{JAVA_PLUGIN};", PUBLIC),
        ("loadClass", "(Ljava/lang/String;ZZZ)Ljava/lang/Class;", PUBLIC),
    ],
    JAVA_PLUGIN: [
        ("<init>", "()V", PUBLIC),
        ("onLoad", "()V", PUBLIC),
        ("onDisable", "()V", PUBLIC),
        ("setEnabled", "(Z)V", PUBLIC | FINAL),
        ("getCommand", "(Ljava/lang/String;)Lorg/bukkit/command/PluginCommand;", PUBLIC),
    ],
    "org/bukkit/command/PluginCommand": [
        ("<init>", f"(Ljava/lang/String;L{PLUGIN};)V", 0),
        ("getPlugin", f"()L{PLUGIN};", PUBLIC),
        ("execute", "(Lorg/bukkit/command/CommandSender;Ljava/lang/String;[Ljava/lang/String;)Z", PUBLIC),
    ],
    "org/bukkit/plugin/ServicesManager": [
        ("register", f"(Ljava/lang/Class;Ljava/lang/Object;L{PLUGIN};Lorg/bukkit/plugin/ServicePriority;)V",
         PUBLIC),
        ("unregisterAll", f"(L{PLUGIN};)V", PUBLIC),
    ],
}


def prove_commands_lifecycle(archive):
    """Check the real Paper J3 registrar route from bytes, without loading any class."""
    lifecycle = "io/papermc/paper/plugin/lifecycle/event/"
    types = lifecycle + "types/"
    registrar = lifecycle + "registrar/"
    brigadier = "io/papermc/paper/command/brigadier/"
    commands = brigadier + "Commands"
    event_type = types + "LifecycleEventType"
    prioritized = event_type + "$Prioritizable"
    events = types + "LifecycleEvents"
    fields = {}
    actual, _, _ = methods(archive.read(events + ".class"), linkage=True, fields=fields)
    signature = (
        f"L{prioritized}<L{lifecycle}LifecycleEventOwner;"
        f"L{registrar}ReloadableRegistrarEvent<L{commands};>;>;"
    )
    if actual != events or fields.get((b"COMMANDS", f"L{prioritized};".encode())) != (
            PUBLIC | STATIC | FINAL, (signature.encode(),)):
        raise ValueError("unexpected Paper LifecycleEvents.COMMANDS field ABI")
    for cls, name, desc, parent in (
        (event_type, "newHandler",
         f"(L{lifecycle}handler/LifecycleEventHandler;)"
         f"L{lifecycle}handler/configuration/LifecycleEventHandlerConfiguration;", None),
        (registrar + "RegistrarEvent", "registrar", f"()L{registrar}Registrar;",
         lifecycle + "LifecycleEvent"),
        (commands, "register", "(Ljava/lang/String;Ljava/lang/String;Ljava/util/Collection;"
         f"L{brigadier}BasicCommand;)Ljava/util/Set;", registrar + "Registrar"),
    ):
        actual, ancestry, members = methods(archive.read(cls + ".class"), linkage=True)
        if (actual != cls or (parent is not None and parent not in ancestry)
                or members.get((name.encode(), desc.encode())) != PUBLIC | ABSTRACT):
            raise ValueError(f"unexpected Paper command lifecycle ABI: {cls}.{name}{desc}")
    print("PASS: Paper command lifecycle field, handler, registrar and BasicCommand ABI verified offline.")


def prove_server_route(bukkit, server, unsafe):
    """Prove exact route and necessary proxy linkage surface without initialization."""
    def member(signature):
        if bukkit.count(signature) != 1:
            raise ValueError(f"unexpected Bukkit method {signature}")
        return bukkit.split(signature, 1)[1].split("\n\n", 1)[0]

    getter = member("public static org.bukkit.UnsafeValues getUnsafe();")
    setter = member("public static void setServer(org.bukkit.Server);")
    version = member("public static java.lang.String getVersionMessage();")
    if not re.search(
            r"getstatic +#\d+ +// Field server:Lorg/bukkit/Server;\n"
            r"\s*3: invokeinterface +#\d+, +1 +// InterfaceMethod "
            r"org/bukkit/Server.getUnsafe:\(\)Lorg/bukkit/UnsafeValues;\n"
            r"\s*8: areturn", getter):
        raise ValueError("unexpected Bukkit.getUnsafe delegation")
    ordered = (
        "String Cannot redefine singleton Server",
        "Field server:Lorg/bukkit/Server;",
        "InterfaceMethod org/bukkit/Server.getLogger:()Ljava/util/logging/Logger;",
        "Method getVersionMessage:()Ljava/lang/String;",
    )
    left = setter
    for marker in ordered:
        if marker not in left:
            raise ValueError(f"missing ordered Bukkit.setServer requirement: {marker}")
        left = left.split(marker, 1)[1]
    if "InterfaceMethod io/papermc/paper/ServerBuildInfo.buildInfo:" not in version:
        raise ValueError("missing Paper server-build-info dependency")
    # These are direct types only. A JDK dynamic proxy links full signatures and
    # their transitive closure, even when its handler refuses every other method.
    def direct_types(disassembly):
        return {name for descriptor in re.findall(r"^\s*descriptor: (.*)$",
                                                  disassembly, re.MULTILINE)
                for name in re.findall(r"L([^;]+);", descriptor)
                if not name.startswith("java/")}
    server_types = direct_types(server)
    unsafe_types = direct_types(unsafe)
    if ("org/bukkit/UnsafeValues" not in server_types
            or "org/bukkit/plugin/java/JavaPlugin" not in unsafe_types
            or len(server_types) < 20 or len(unsafe_types) < 10):
        raise ValueError("unexpected direct startup proxy signature surface")
    print("PASS: genuine Bukkit delegates getUnsafe to Server; setServer needs logger and build info.")
    print(f"Paper proxy linkage lower bound: Server {len(server_types)}, "
          f"UnsafeValues {len(unsafe_types)} direct non-JDK descriptor types; not loaded.")


def prove_constructor_order(raw, java):
    # javap reads the already pinned bytes; it does not initialize these classes.
    with TemporaryDirectory(prefix="morecore-paper-constructor-") as directory:
        jar = Path(directory) / "pinned-paper.jar"
        jar.write_bytes(raw)
        def disassemble(name, *flags):
            return subprocess.run(
                [java, "-Duser.language=en", "-Duser.country=US", "-m",
                 "jdk.jdeps/com.sun.tools.javap.Main", *flags, "-classpath",
                 str(jar), name],
                check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                timeout=30, encoding="utf-8").stdout

        output = disassemble(JAVA_PLUGIN.replace("/", "."), "-c", "-p")
        bukkit = disassemble("org.bukkit.Bukkit", "-c", "-p")
        server = disassemble("org.bukkit.Server", "-s")
        unsafe = disassemble("org.bukkit.UnsafeValues", "-s")
    prove_server_route(bukkit, server, unsafe)
    begin = "public org.bukkit.plugin.java.JavaPlugin();"
    end = "protected org.bukkit.plugin.java.JavaPlugin("
    if output.count(begin) != 1 or output.count(end) != 1:
        raise ValueError("unexpected pinned JavaPlugin constructor form")
    constructor = output.split(begin, 1)[1].split(end, 1)[0]
    required = (
        "Method org/bukkit/Bukkit.getUnsafe:()Lorg/bukkit/UnsafeValues;",
        "InterfaceMethod org/bukkit/UnsafeValues.createPluginLifecycleEventManager:"
        f"(L{JAVA_PLUGIN};Ljava/util/function/BooleanSupplier;)L{MANAGER};",
        f"// class {LOADER}",
        f"InterfaceMethod {LOADER}.init:(L{JAVA_PLUGIN};)V",
        "String JavaPlugin requires to be created by a valid classloader.",
    )
    cursor = 0
    for marker in required:
        found = constructor.find(marker, cursor)
        if found < 0:
            raise ValueError(f"missing ordered Paper constructor requirement: {marker}")
        cursor = found + len(marker)
    print("PASS: genuine Paper constructor requires lifecycle capability before configured-loader init; not executed.")



def proxy_ancestry_inventory(raw, libraries):
    """Pinned structural lower bound; no exceptions, verifier or Code closure."""
    profile = Path(__file__).with_name("test-paper-owned-bootstrap.py")
    pins, = [ast.literal_eval(node.value) for node in ast.parse(profile.read_text()).body
             if isinstance(node, ast.Assign)
             and any(isinstance(target, ast.Name) and target.id == "DEPENDENCIES"
                     for target in node.targets)]
    roots = ("org/bukkit/Server", "org/bukkit/UnsafeValues")
    with ExitStack() as stack:
        indexes = {}
        jars = {"paper": stack.enter_context(zipfile.ZipFile(io.BytesIO(raw)))}
        for name, digest in sorted(pins.items()):
            with (libraries / name).open("rb") as file:
                data = file.read(32 * 1024 * 1024 + 1)
            if len(data) > 32 * 1024 * 1024 or hashlib.sha256(data).hexdigest() != digest:
                raise ValueError(f"unverified dependency: {name}")
            jars[name] = stack.enter_context(zipfile.ZipFile(io.BytesIO(data)))
        for module, jar in jars.items():
            for item in jar.namelist():
                if item.endswith(".class") and not item.startswith("META-INF/"):
                    indexes.setdefault(item[:-6], []).append(module)

        def resolve(name):
            owners = indexes.get(name, [])
            if len(owners) != 1:
                return None, None, ",".join(owners) if owners else "-"
            module, = owners
            actual, ancestry, members = methods(jars[module].read(name + ".class"), linkage=True)
            if actual != name:
                raise ValueError(f"wrong class identity: {name}")
            return ancestry, members, module

        interfaces = list(roots)
        interface_seen = set()
        targets = set(roots)
        while interfaces:
            name = interfaces.pop()
            if name in interface_seen or name.startswith("java/"):
                continue
            interface_seen.add(name)
            parents, members, _ = resolve(name)
            if parents is None:
                raise ValueError(f"unresolved proxy superinterface: {name}")
            interfaces.extend(parents)
            targets.update(parents)
            for (_, desc), flags in members.items():
                if flags & PUBLIC and not flags & STATIC:
                    targets.update(part.decode("ascii") for part in re.findall(rb"L([^;]+);", desc))

        seen = {}
        todo = sorted(targets)
        while todo:
            name = todo.pop()
            if name in seen:
                continue
            if len(seen) >= 512:
                raise ValueError("proxy ancestry inventory exceeds scope")
            if name.startswith("java/"):
                seen[name] = "jdk"
                continue
            parents, _, module = resolve(name)
            seen[name] = module
            if parents is not None:
                todo.extend(parents)
        unresolved = sorted(name for name, value in seen.items() if value == "-" or "," in value)
        canonical = "".join(f"{name} {module}\n" for name, module in sorted(seen.items()))
        digest = hashlib.sha256(canonical.encode("ascii")).hexdigest()
        if unresolved or (len(seen), digest) != (200,
                "17e8c1a3926c3bfc6831b08c1511edb77b859109ba9c9219eb8ba8abfaa864be"):
            raise ValueError(f"unexpected proxy ancestry inventory: {digest}; unresolved={unresolved}")
        print(f"Paper proxy ancestry inventory: {len(seen)} names, SHA256 {digest}.")
        print("Unresolved proxy ancestry: " + (", ".join(unresolved) or "none"))
        print("PASS: bounded proxy ancestry inspected offline; not a runtime admission list.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("paper_api", type=argparse.FileType("rb"))
    parser.add_argument("--constructor-java", help="absolute JDK java path for offline disassembly")
    parser.add_argument("--proxy-ancestry-lib", type=Path, help="directory with the pinned owned Paper dependencies")
    args = parser.parse_args()
    if args.constructor_java and not Path(args.constructor_java).is_absolute():
        parser.error("--constructor-java must be an absolute path")
    # Read once, bounded, to validate the same bytes actually inspected below.
    with args.paper_api as jar:
        raw = jar.read(8 * 1024 * 1024 + 1)
    if len(raw) > 8 * 1024 * 1024 or hashlib.sha256(raw).hexdigest() != PAPER_SHA256:
        parser.exit(1, f"FAIL: pinned Paper API {PAPER_BUILD} SHA256 mismatch\n")
    with zipfile.ZipFile(io.BytesIO(raw)) as archive:
        for cls, required in SPEC.items():
            present = methods(archive.read(cls + ".class"))
            for name, descriptor, flags in required:
                actual = present.get((name.encode(), descriptor.encode()))
                if actual is None or actual & (PUBLIC | PROTECTED | STATIC | FINAL) != flags:
                    parser.exit(1, f"FAIL: ABI mismatch {cls}.{name}{descriptor} flags={actual!r}\n")
        prove_commands_lifecycle(archive)
    print(f"PASS: Paper API {PAPER_BUILD}, Java 21, "
          f"{sum(map(len, SPEC.values()))} member signatures, no classloading")

    if args.constructor_java:
        prove_constructor_order(raw, args.constructor_java)
    if args.proxy_ancestry_lib:
        proxy_ancestry_inventory(raw, args.proxy_ancestry_lib)


if __name__ == "__main__":
    main()
