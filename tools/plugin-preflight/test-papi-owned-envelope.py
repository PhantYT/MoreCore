"""Network-isolated, repo-owned lifecycle probe. Verifies optional stock JAR bytes but never loads them."""
import os
from contextlib import ExitStack
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile

BASE = Path(__file__).resolve().parent
PROFILE = runpy.run_path(str(BASE / "check-pinned-papi.py"))
NET = runpy.run_path(str(BASE / "test-vault-disabled-profile.py"))
ENV = {"PATH": "/usr/bin:/bin", "LANG": "C", "LC_ALL": "C"}
DONE = "PASS: owned placeholder lifecycle with egress disabled; stock PlaceholderAPI not launched."
INERT_JAVA = r"""
package proof;
public final class AdmissionOnly {
    static { if (AdmissionOnly.class != null) throw new AssertionError("unexpected initialization"); }
}
"""
LIFECYCLE_JAVA = r"""
package proof;
public final class LifecycleOnly {
    private int phase;
    public boolean onLoad() {
        if (phase != 0) return false;
        phase = 1;
        return true;
    }
    public boolean onEnable() {
        if (phase != 1) return false;
        phase = 2;
        return true;
    }
    public boolean onDisable() {
        if (phase != 2) return false;
        phase = 3;
        return true;
    }
}
"""
PAPER_JAVA = r"""
package proof;
public final class PaperAncestry extends org.bukkit.plugin.java.JavaPlugin {
    static { if (PaperAncestry.class != null) throw new AssertionError("unexpected init"); }
}
"""
PAPER_NAMES = (
    "org.bukkit.plugin.java.JavaPlugin", "org.bukkit.plugin.PluginBase", "org.bukkit.plugin.Plugin",
    "org.bukkit.command.TabExecutor", "org.bukkit.command.TabCompleter", "org.bukkit.command.CommandExecutor",
    "io.papermc.paper.plugin.lifecycle.event.LifecycleEventOwner", "net.kyori.adventure.key.Namespaced",
)
PAPER_HOST_NAMES = (
    "org.bukkit.Server", "org.bukkit.UnsafeValues",
    "org.bukkit.plugin.messaging.PluginMessageRecipient",
    "io.papermc.paper.plugin.lifecycle.event.LifecycleEventManager",
    "net.kyori.adventure.audience.ForwardingAudience",
    "net.kyori.adventure.audience.Audience", "net.kyori.adventure.pointer.Pointered",
)
PAPER_REGISTRATION_NAMES = (
    "io.papermc.paper.plugin.lifecycle.event.LifecycleEventManager",
    "io.papermc.paper.plugin.lifecycle.event.LifecycleEvent",
    "io.papermc.paper.plugin.lifecycle.event.handler.LifecycleEventHandler",
    "io.papermc.paper.plugin.lifecycle.event.handler.configuration.LifecycleEventHandlerConfiguration",
    "io.papermc.paper.plugin.lifecycle.event.types.LifecycleEventType",
)
OWNED_JAVA = r"""
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import java.util.function.Predicate;

public final class OwnedPapiEnvelope {
    interface Expansion { String request(String parameter); }

    static final class Host {
        private enum State { NEW, LOADED, ENABLED, DISABLED }
        private final Map<String, Expansion> local = new HashMap<>();
        private State state = State.NEW;
        private int pending;
        void load() {
            if (state != State.NEW) throw new IllegalStateException();
            state = State.LOADED;
        }
        void enable() {
            if (state != State.LOADED) throw new IllegalStateException();
            state = State.ENABLED;
            pending = 1;
        }
        private void enabled() {
            if (state != State.ENABLED) throw new IllegalStateException();
        }
        boolean register(String key, Expansion owned, Predicate<String> event) {
            enabled();
            if (!key.equals("fixture") || local.containsKey(key) || !event.test(key)) return false;
            enabled(); // A lifecycle callback could have revoked the host.
            local.put(key, owned);
            return true;
        }
        String parse(String value) {
            enabled();
            // Tiny owned witness for only the fixed %id_parameter% form; not a PAPI parser.
            if (!(value.startsWith("%") && value.endsWith("%"))) return value;
            int separator = value.indexOf('_');
            if (separator <= 1) return value;
            var found = local.get(value.substring(1, separator).toLowerCase(Locale.ROOT));
            if (found == null) return value;
            var replacement = found.request(value.substring(separator + 1, value.length() - 1));
            enabled();
            return replacement == null ? value : replacement;
        }
        void disable() {
            state = State.DISABLED;
            pending = 0;
            local.clear();
        }
    }

    private static void require(boolean value) {
        if (!value) throw new AssertionError();
    }
    private static void refused(Runnable attempt) {
        try {
            attempt.run();
            throw new AssertionError("lifecycle not enforced");
        } catch (IllegalStateException expected) { }
    }
    static final class AdmissionLoader extends ClassLoader {
        private final byte[] owned;
        private final byte[] lifecycle;
        AdmissionLoader(byte[] owned, byte[] lifecycle) {
            super(null);
            this.owned = owned.clone();
            this.lifecycle = lifecycle.clone();
        }
        @Override protected synchronized Class<?> loadClass(String name, boolean resolve)
                throws ClassNotFoundException {
            if (name.equals("java.lang.Object")) return super.loadClass(name, resolve);
            byte[] bytes = switch (name) {
                case "proof.AdmissionOnly" -> owned;
                case "proof.LifecycleOnly" -> lifecycle;
                default -> throw new ClassNotFoundException(name);
            };
            Class<?> type = findLoadedClass(name);
            if (type == null) type = defineClass(name, bytes, 0, bytes.length);
            if (resolve) resolveClass(type);
            return type;
        }
    }

    private static byte[] readSealed(String filename, String expectedPin, int limit) throws Exception {
        var path = java.nio.file.Path.of("/sealed", filename);
        require(!java.nio.file.Files.isWritable(path));
        byte[] owned;
        try (var stream = java.nio.file.Files.newInputStream(path)) {
            owned = stream.readNBytes(limit + 1);
        }
        require(owned.length > 0 && owned.length <= limit);
        var digest = java.security.MessageDigest.getInstance("SHA-256").digest(owned);
        require(java.util.HexFormat.of().formatHex(digest).equals(expectedPin));
        return owned;
    }

    private static void proveAdmission(String admissionPin, String lifecyclePin) throws Throwable {
        require(ClassLoader.getSystemResource("proof/AdmissionOnly.class") == null);
        require(ClassLoader.getSystemResource("proof/LifecycleOnly.class") == null);
        var loader = new AdmissionLoader(readSealed("AdmissionOnly.class", admissionPin, 4096),
                readSealed("LifecycleOnly.class", lifecyclePin, 4096));
        var admitted = loader.loadClass("proof.AdmissionOnly", true);
        require(admitted.getClassLoader() == loader);
        require(Class.forName("proof.AdmissionOnly", false, loader) == admitted);
        for (String denied : new String[]{"java.lang.System", "OwnedPapiEnvelope",
                "me.clip.placeholderapi.PlaceholderAPIPlugin"}) {
            try {
                loader.loadClass(denied);
                throw new AssertionError("Unexpected fallback for " + denied);
            } catch (ClassNotFoundException expected) { }
        }
        System.out.println("PASS: fixed sealed owned class resolved without initialization or classpath fallback.");
        proveLifecycle(loader);
    }

    private static void proveLifecycle(AdmissionLoader loader) throws Throwable {
        var type = Class.forName("proof.LifecycleOnly", false, loader);
        require(type.getClassLoader() == loader);
        var access = java.lang.invoke.MethodHandles.publicLookup();
        var descriptor = java.lang.invoke.MethodType.methodType(boolean.class);
        var load = access.findVirtual(type, "onLoad", descriptor);
        var enable = access.findVirtual(type, "onEnable", descriptor);
        var disable = access.findVirtual(type, "onDisable", descriptor);
        try {
            access.findVirtual(type, "onEnable", java.lang.invoke.MethodType.methodType(void.class));
            throw new AssertionError("Wrong method descriptor accepted");
        } catch (NoSuchMethodException expected) { }
        var instance = type.getConstructor().newInstance();
        require(!(boolean) enable.invoke(instance) && !(boolean) disable.invoke(instance));
        require((boolean) load.invoke(instance) && !(boolean) load.invoke(instance));
        require((boolean) enable.invoke(instance) && !(boolean) enable.invoke(instance));
        require((boolean) disable.invoke(instance) && !(boolean) disable.invoke(instance));
        require(!(boolean) enable.invoke(instance) && !(boolean) load.invoke(instance));
        System.out.println("PASS: fixed sealed owned lifecycle matched exact descriptors and refused re-enable.");
    }

    private static void provePaperAncestry(String pin, boolean verifyHost) throws Exception {
        byte[] envelope = readSealed("paper-ancestry.bin", pin, verifyHost ? 131072 : 65536);
        var allowed = new java.util.HashMap<String, byte[]>();
        var registration = new java.util.HashMap<String, byte[]>();
        try (var stream = new java.io.DataInputStream(new java.io.ByteArrayInputStream(envelope))) {
            for (String name : new String[]{ "org.bukkit.plugin.java.JavaPlugin", "org.bukkit.plugin.PluginBase",
                    "org.bukkit.plugin.Plugin", "org.bukkit.command.TabExecutor", "org.bukkit.command.TabCompleter",
                    "org.bukkit.command.CommandExecutor", "io.papermc.paper.plugin.lifecycle.event.LifecycleEventOwner",
                    "net.kyori.adventure.key.Namespaced", "proof.PaperAncestry" }) {
                int size = stream.readInt();
                require(size > 0 && size <= envelope.length);
                byte[] bytes = stream.readNBytes(size);
                require(bytes.length == size && ClassLoader.getSystemResource(name.replace('.', '/') + ".class") == null);
                allowed.put(name, bytes);
            }
            if (verifyHost) for (String name : new String[]{
                    "org.bukkit.Server", "org.bukkit.UnsafeValues", "org.bukkit.plugin.messaging.PluginMessageRecipient",
                    "io.papermc.paper.plugin.lifecycle.event.LifecycleEventManager",
                    "net.kyori.adventure.audience.ForwardingAudience", "net.kyori.adventure.audience.Audience",
                    "net.kyori.adventure.pointer.Pointered"}) {
                int size = stream.readInt();
                require(size > 0 && size <= envelope.length);
                byte[] bytes = stream.readNBytes(size);
                require(bytes.length == size && ClassLoader.getSystemResource(name.replace('.', '/') + ".class") == null);
                require(allowed.putIfAbsent(name, bytes) == null);
            }
            if (verifyHost) for (String name : new String[]{
                    "io.papermc.paper.plugin.lifecycle.event.LifecycleEventManager",
                    "io.papermc.paper.plugin.lifecycle.event.LifecycleEvent",
                    "io.papermc.paper.plugin.lifecycle.event.handler.LifecycleEventHandler",
                    "io.papermc.paper.plugin.lifecycle.event.handler.configuration.LifecycleEventHandlerConfiguration",
                    "io.papermc.paper.plugin.lifecycle.event.types.LifecycleEventType"}) {
                int size = stream.readInt();
                require(size > 0 && size <= envelope.length);
                byte[] bytes = stream.readNBytes(size);
                require(bytes.length == size && ClassLoader.getSystemResource(name.replace('.', '/') + ".class") == null);
                require(registration.putIfAbsent(name, bytes) == null);
            }
            require(stream.read() == -1);
        }
        byte[] fixtureBytes = allowed.remove("proof.PaperAncestry");
        var host = new ClassLoader(null) {
            @Override protected Class<?> findClass(String name) throws ClassNotFoundException {
                var bytes = allowed.get(name);
                if (bytes == null) throw new ClassNotFoundException(name);
                return defineClass(name, bytes, 0, bytes.length);
            }
            @Override protected synchronized Class<?> loadClass(String name, boolean resolve)
                    throws ClassNotFoundException {
                if (name.equals("java.lang.Object") || (verifyHost && name.equals("java.util.function.BooleanSupplier")))
                    return super.loadClass(name, resolve);
                if (!allowed.containsKey(name)) throw new ClassNotFoundException(name);
                Class<?> type = findLoadedClass(name);
                if (type == null) type = findClass(name);
                if (resolve) resolveClass(type);
                return type;
            }
        };
        var fixtureLoader = paperChild(host, "proof.PaperAncestry", fixtureBytes);
        var fixture = Class.forName("proof.PaperAncestry", false, fixtureLoader);
        var api = Class.forName("org.bukkit.plugin.java.JavaPlugin", false, host);
        require(fixture.getSuperclass() == api && fixture.asSubclass(api) == fixture);
        require(fixture.getClassLoader() == fixtureLoader && api.getClassLoader() == host);
        if (verifyHost) {
            var server = Class.forName("org.bukkit.Server", false, host);
            var unsafe = Class.forName("org.bukkit.UnsafeValues", false, host);
            var manager = Class.forName("io.papermc.paper.plugin.lifecycle.event.LifecycleEventManager", false, host);
            require(server.getClassLoader() == host && unsafe.getClassLoader() == host && manager.getClassLoader() == host);
            // Exact lookup itself forces a wider linkage surface on this pinned API/JDK.
            // Verify that the narrow loader refuses it, without expanding the fixture.
            var lookup = java.lang.invoke.MethodHandles.publicLookup();
            try {
                lookup.findVirtual(server, "getUnsafe", java.lang.invoke.MethodType.methodType(unsafe));
                throw new AssertionError("Unexpected Paper Server lookup admission");
            } catch (IllegalAccessException expected) {
                require(expected.getCause() instanceof NoClassDefFoundError missing &&
                        "net/kyori/adventure/text/Component".equals(missing.getMessage()) &&
                        missing.getCause() instanceof ClassNotFoundException);
            }
            System.out.println("PASS: jailed host refuses exact Paper Server lookup on an unadmitted descriptor.");
            provePaperRegistration(registration);
        } else mustNotLoad(host, "org.bukkit.Server");
        for (String name : new String[]{"java.lang.System",
                "me.clip.placeholderapi.PlaceholderAPIPlugin"}) {
            try {
                host.loadClass(name);
                throw new AssertionError("Unexpected fallback for " + name);
            } catch (ClassNotFoundException expected) { }
        }
        System.out.println("PASS: fixed sealed first-party class has genuine Paper JavaPlugin ancestry without initialization.");

        // The archive was SHA-verified, sealed, and kept off the classpath.
        // Extract just its exact entry class, not its resources or dependencies.
        String pluginName = "me.clip.placeholderapi.PlaceholderAPIPlugin";
        String entryName = pluginName.replace('.', '/') + ".class";
        byte[] entryBytes;
        try (var archive = new java.util.zip.ZipFile("/sealed/PlaceholderAPI.jar")) {
            var entry = archive.getEntry(entryName);
            require(entry != null && !entry.isDirectory() && entry.getSize() > 0 && entry.getSize() <= 65536);
            try (var input = archive.getInputStream(entry)) {
                entryBytes = input.readNBytes(65537);
                require(entryBytes.length == entry.getSize());
            }
        }
        {
            var loader = paperChild(host, pluginName, entryBytes);
            var stock = Class.forName(pluginName, false, loader);
            require(stock.getSuperclass() == api && stock.getClassLoader() == loader);
            require(ClassLoader.getSystemResource(entryName) == null);
            for (String denied : new String[] {"me.clip.placeholderapi.PlaceholderAPI",
                    "org.bukkit.Server", "org.bukkit.UnsafeValues", "org.bukkit.Bukkit",
                    "io.papermc.paper.plugin.provider.classloader.ConfiguredPluginClassLoader",
                    "java.lang.System", "proof.PaperAncestry",
                    "org.bukkit.plugin.PluginBase", "net.kyori.adventure.key.Namespaced"}) {
                try {
                    Class.forName(denied, false, loader);
                    throw new AssertionError("Unexpected fallback for " + denied);
                } catch (ClassNotFoundException expected) { }
            }
            System.out.println("PASS: exact sealed stock PlaceholderAPI entry loaded without initialization.");
            require(Class.forName("org.bukkit.plugin.PluginBase", false, host) == api.getSuperclass());
            System.out.println("PASS: sealed stock child shares only the exact Paper entry ancestry identity.");
        }
    }

    private static void provePaperRegistration(java.util.Map<String, byte[]> entries) throws Exception {
        var loader = new ClassLoader(null) {
            @Override protected Class<?> findClass(String name) throws ClassNotFoundException {
                var bytes = entries.get(name);
                if (bytes == null) throw new ClassNotFoundException(name);
                return defineClass(name, bytes, 0, bytes.length);
            }
            @Override protected synchronized Class<?> loadClass(String name, boolean resolve)
                    throws ClassNotFoundException {
                if (name.equals("java.lang.Object") || name.equals("java.lang.String"))
                    return super.loadClass(name, resolve);
                if (!entries.containsKey(name)) throw new ClassNotFoundException(name);
                Class<?> type = findLoadedClass(name);
                if (type == null) type = findClass(name);
                if (resolve) resolveClass(type);
                return type;
            }
        };
        String base = "io.papermc.paper.plugin.lifecycle.event.";
        var manager = Class.forName(base + "LifecycleEventManager", false, loader);
        var type = Class.forName(base + "types.LifecycleEventType", false, loader);
        var handler = Class.forName(base + "handler.LifecycleEventHandler", false, loader);
        var config = Class.forName(base + "handler.configuration.LifecycleEventHandlerConfiguration", false, loader);
        var event = Class.forName(base + "LifecycleEvent", false, loader);
        for (var api : new Class<?>[]{manager, type, handler, config, event}) {
            require(api.isInterface() && api.getClassLoader() == loader);
        }
        var lookup = java.lang.invoke.MethodHandles.publicLookup();
        var pair = java.lang.invoke.MethodType.methodType(void.class, type, handler);
        var configured = java.lang.invoke.MethodType.methodType(void.class, config);
        require(lookup.findVirtual(manager, "registerEventHandler", pair).type().equals(pair.insertParameterTypes(0, manager)));
        require(lookup.findVirtual(manager, "registerEventHandler", configured).type().equals(configured.insertParameterTypes(0, manager)));
        try {
            lookup.findVirtual(manager, "registerEventHandler", java.lang.invoke.MethodType.methodType(void.class, event));
            throw new AssertionError("Unexpected Paper registration overload");
        } catch (NoSuchMethodException expected) { }
        mustNotLoad(loader, "java.lang.System");
        mustNotLoad(loader, "org.bukkit.Server");
        mustNotLoad(loader, "me.clip.placeholderapi.PlaceholderAPIPlugin");
        System.out.println("PASS: isolated host resolves both exact Paper registration overloads without invocation.");
    }

    private static void mustNotLoad(ClassLoader loader, String name) throws Exception {
        try {
            Class.forName(name, false, loader);
            throw new AssertionError("Unexpected fallback for " + name);
        } catch (ClassNotFoundException expected) { }
    }

    private static ClassLoader paperChild(ClassLoader host, String ownName, byte[] bytes) {
        return new ClassLoader(null) {
            @Override protected synchronized Class<?> loadClass(String name, boolean resolve)
                    throws ClassNotFoundException {
                if (name.equals("org.bukkit.plugin.java.JavaPlugin")) return host.loadClass(name);
                if (!name.equals(ownName)) throw new ClassNotFoundException(name);
                Class<?> type = findLoadedClass(name);
                if (type == null) type = defineClass(name, bytes, 0, bytes.length);
                if (resolve) resolveClass(type);
                return type;
            }
        };
    }

    public static void main(String[] args) throws Throwable {
        proveAdmission(args[1], args[2]);
        if (args.length >= 4) {
            var archive = java.nio.file.Path.of("/sealed/PlaceholderAPI.jar");
            var digest = java.security.MessageDigest.getInstance("SHA-256")
                .digest(java.nio.file.Files.readAllBytes(archive));
            require(java.util.HexFormat.of().formatHex(digest).equals(args[3]));
            require(ClassLoader.getSystemResource("me/clip/placeholderapi/PlaceholderAPIPlugin.class") == null);
            try (var unexpected = java.nio.file.Files.newByteChannel(archive, java.nio.file.StandardOpenOption.WRITE)) {
                throw new AssertionError("Sealed stock artifact accepted a write handle");
            } catch (java.io.IOException expected) {
                require(!java.nio.file.Files.isWritable(archive));
            }
            System.out.println("PASS: jailed JVM verified sealed stock bytes off classpath; write refused.");
        }
        if (args.length >= 5) provePaperAncestry(args[4], args.length == 6);
        if (args.length >= 1) {
            var path = java.nio.file.Path.of(args[0]);
            if (java.nio.file.Files.exists(path) || java.nio.file.Files.exists(java.nio.file.Path.of("/proc/self")) ||
                    !java.nio.file.Files.isRegularFile(java.nio.file.Path.of("/work/plugins/PlaceholderAPI/config.yml")))
                throw new AssertionError("Owned filesystem boundary failed");
            System.out.println("PASS: jailed owned JVM sees its profile but not host witness or procfs.");
        }
        var host = new Host();
        host.load();
        refused(() -> host.parse("literal"));
        host.enable();
        require(!host.register("fixture", p -> "not-admitted", id -> false));
        require(host.parse("%fixture_value%").equals("%fixture_value%"));
        require(host.register("fixture", p -> p.equals("value") ? "owned-value" : null, id -> true));
        require(host.parse("literal").equals("literal"));
        require(host.parse("%FIXTURE_value%").equals("owned-value"));
        require(host.parse("%fixture_unknown%").equals("%fixture_unknown%"));
        require(host.parse("%missing_value%").equals("%missing_value%"));
        host.disable();
        require(host.pending == 0 && host.local.isEmpty());
        refused(() -> host.parse("%fixture_value%"));

        var revoked = new Host();
        revoked.load();
        revoked.enable();
        refused(() -> revoked.register("fixture", p -> "never-registered", id -> {
            revoked.disable();
            return true;
        }));
        require(revoked.pending == 0 && revoked.local.isEmpty());
        System.out.println("PASS: fixed parse, event veto, reentrant revocation and cleanup on owned Java");
    }
}
"""


def jailed_run(scratch, outside, stock, paper_classes, verify_host):
    # This fixed system JRE is the only one available in the jail; no caller path is mounted.
    jre = "/usr/lib/jvm/java-21-openjdk-amd64"
    jail = scratch / "jail"
    jail.mkdir()
    for name in ("work", "tmp", "dev"):
        (jail / name).mkdir()
    for name in ("lib", "lib64"):
        (jail / name).symlink_to(f"usr/{name}")

    def command(*args):
        subprocess.run(args, env=ENV, stdin=subprocess.DEVNULL, close_fds=True, timeout=5, check=True)

    command("/usr/bin/mount", "--make-rprivate", "/")
    with ExitStack() as mounts:
        def bind(source, target, flags):
            if Path(source).is_file() or source.startswith("/dev/"):
                target.parent.mkdir(parents=True, exist_ok=True)
                target.touch()
            else:
                target.mkdir(parents=True, exist_ok=True)
            command("/usr/bin/mount", "--bind", source, str(target))
            mounts.callback(command, "/usr/bin/umount", str(target))
            command("/usr/bin/mount", "-o", "remount,bind,ro,nosuid," + flags, str(target))

        for source in ("/usr/lib", "/usr/lib64", "/usr/bin/setpriv", "/etc/java-21-openjdk"):
            bind(source, jail / source.lstrip("/"), "nodev")
        for dev in ("null", "random", "urandom"):
            bind(f"/dev/{dev}", jail / "dev" / dev, "noexec")
        # Only the fixture and exact configs are copied, not the supplied JDK or anything from an archive.
        for fixture in scratch.glob("OwnedPapiEnvelope*.class"):
            (jail / "work" / fixture.name).write_bytes(fixture.read_bytes())
        import shutil
        shutil.copytree(scratch / "plugins", jail / "work" / "plugins")

        inert = scratch / "proof" / "AdmissionOnly.class"
        bind(str(inert), jail / "sealed" / inert.name, "nodev,noexec")
        pin = PROFILE["sha256"](inert.read_bytes()).hexdigest()
        lifecycle = scratch / "proof" / "LifecycleOnly.class"
        bind(str(lifecycle), jail / "sealed" / lifecycle.name, "nodev,noexec")
        lifecycle_pin = PROFILE["sha256"](lifecycle.read_bytes()).hexdigest()
        if stock is not None:
            bind(str(stock), jail / "sealed" / "PlaceholderAPI.jar", "nodev,noexec")

        extra = []
        if paper_classes is not None:
            bind(str(paper_classes), jail / "sealed" / paper_classes.name, "nodev,noexec")
            extra.append(PROFILE["sha256"](paper_classes.read_bytes()).hexdigest())

        def confine():
            os.chroot(jail)
            os.chdir("/work")

        subprocess.run(["/usr/bin/setpriv", "--bounding-set=-all", "--inh-caps=-all", "--ambient-caps=-all",
                        "--no-new-privs", f"{jre}/bin/java", "-XX:-UsePerfData",
                        "-Djava.io.tmpdir=/tmp", "-Duser.home=/tmp", "-cp", "/work", "OwnedPapiEnvelope", str(outside), pin, lifecycle_pin,
                        *([PROFILE["RUNTIME_PIN"]] if stock is not None else []), *extra, *(["host-only"] if verify_host else [])],
                       env={**ENV, "LD_LIBRARY_PATH": f"{jre}/lib:{jre}/lib/server"}, stdin=subprocess.DEVNULL,
                       close_fds=True, preexec_fn=confine, timeout=5, check=True)


def child(outer, java, archive=None, api_inputs=None):
    # Fail before any JVM starts unless the kernel namespace/route/egress checks pass.
    NET["require_isolated"](outer)
    # Own the staged source, classpath, and profile from birth. The child never
    # accepts an external classpath or a pre-existing scratch directory.
    with tempfile.TemporaryDirectory(prefix="morecore-papi-owned-") as directory:
        scratch = Path(directory)
        stock = None
        if archive is not None:
            require = PROFILE["require"]
            require(archive.is_file() and not archive.is_symlink(), "expected a local regular shaded JAR")
            with archive.open("rb") as stream:
                raw = stream.read(PROFILE["RUNTIME_SIZE"] + 1)
            require(len(raw) == PROFILE["RUNTIME_SIZE"] and
                    PROFILE["sha256"](raw).hexdigest() == PROFILE["RUNTIME_PIN"], "release pin mismatch")
            stock = scratch / "sealed-source.jar"
            stock.write_bytes(raw)
            stock.chmod(0o400)
        plugins = scratch / "plugins"
        plugins.mkdir(mode=0o700)
        for folder, contents in PROFILE["PROFILE"].items():
            target = plugins / folder
            target.mkdir(mode=0o700)
            config = target / "config.yml"
            config.write_bytes(contents)
            config.chmod(0o600)
        PROFILE["check_profile"](plugins)
        source = scratch / "OwnedPapiEnvelope.java"
        source.write_text(OWNED_JAVA, encoding="utf-8")
        inert_source = scratch / "AdmissionOnly.java"
        inert_source.write_text(INERT_JAVA, encoding="utf-8")
        lifecycle_source = scratch / "LifecycleOnly.java"
        lifecycle_source.write_text(LIFECYCLE_JAVA, encoding="utf-8")
        jvm = [java, "-XX:-UsePerfData", "-Duser.home=" + str(scratch), "-Djava.io.tmpdir=" + str(scratch)]
        subprocess.run([*jvm, "-m", "jdk.compiler/com.sun.tools.javac.Main", "-proc:none",
                        "-d", str(scratch), source, inert_source, lifecycle_source], cwd=scratch, env=ENV, stdin=subprocess.DEVNULL,
                       close_fds=True, timeout=15, check=True)
        outside = scratch / "outside-jail-witness"
        outside.write_text("synthetic host-only marker", encoding="utf-8")
        paper_classes = None
        verify_host = api_inputs is not None and len(api_inputs) == 3
        if api_inputs is not None:
            import struct
            import zipfile
            names = []
            for path, size, expected in zip(api_inputs, (2811197, 11368, 454911)[:len(api_inputs)], (
                    "c577b181c11a8674310e56c92a91e31c010b7f04c9bd10b91c3be18374401070",
                    "eec172d63db77b40eb7abeeb25f65eedea89bd30264d057b68b12fecb731be5e",
                    "551e536b9ea868f30e72c7900a309b35124ee7d4889fa3b3aed0910299751a26")[:len(api_inputs)], strict=True):
                PROFILE["require"](path.is_file() and not path.is_symlink(), "expected regular API artifact")
                with path.open("rb") as stream:
                    raw = stream.read(size + 1)
                PROFILE["require"](len(raw) == size and PROFILE["sha256"](raw).hexdigest() == expected,
                                   "Paper or Adventure API pin mismatch")
                target = scratch / f"compile-api-{len(names)}.jar"
                target.write_bytes(raw)
                names.append(target)
            witness = scratch / "PaperAncestry.java"
            witness.write_text(PAPER_JAVA, encoding="utf-8")
            subprocess.run([*jvm, "-m", "jdk.compiler/com.sun.tools.javac.Main", "-proc:none",
                            "-cp", os.pathsep.join(map(str, names)), "-d", str(scratch), witness],
                           env=ENV, stdin=subprocess.DEVNULL, close_fds=True, timeout=15, check=True)
            with zipfile.ZipFile(names[0]) as paper, zipfile.ZipFile(names[1]) as key:
                entries = [jar.read(name.replace(".", "/") + ".class") for jar, name in
                           zip([paper] * 7 + [key], PAPER_NAMES, strict=True)]
            entries.append((scratch / "proof/PaperAncestry.class").read_bytes())
            if verify_host:
                with zipfile.ZipFile(names[0]) as paper, zipfile.ZipFile(names[2]) as adventure:
                    entries.extend(jar.read(name.replace(".", "/") + ".class") for jar, name in
                                   zip([paper] * 4 + [adventure] * 3, PAPER_HOST_NAMES, strict=True))
                    entries.extend(paper.read(name.replace(".", "/") + ".class") for name in PAPER_REGISTRATION_NAMES)
            paper_classes = scratch / "paper-ancestry.bin"
            paper_classes.write_bytes(b"".join(struct.pack(">I", len(entry)) + entry for entry in entries))
            paper_classes.chmod(0o400)
        jailed_run(scratch, outside, stock, paper_classes, verify_host)
    print(DONE)


def main():
    if len(sys.argv) in (4, 5, 7, 8) and sys.argv[1] == "--child":
        child(sys.argv[2], Path(sys.argv[3]).resolve(strict=True),
              Path(sys.argv[4]) if len(sys.argv) >= 5 else None,
              tuple(map(Path, sys.argv[5:])) if len(sys.argv) >= 7 else None)
        return
    if len(sys.argv) not in (2, 3, 5, 6) or sys.platform != "linux":
        raise SystemExit("usage: test-papi-owned-envelope.py /absolute/jdk/bin/java [/absolute/official-shaded-PAPI.jar [/absolute/Paper.jar /absolute/adventure-key.jar [/absolute/adventure-api.jar]]] (Linux)")
    java = Path(sys.argv[1]).resolve(strict=True)
    outer = os.readlink("/proc/self/ns/net")
    # A same-namespace invocation must fail before attempting to open a JVM.
    try:
        child(outer, java)
    except RuntimeError as err:
        if str(err) != "Not a new loopback-only network namespace":
            raise
    else:
        raise AssertionError("same network namespace admitted")
    subprocess.run(["/usr/bin/unshare", "-Urnm", sys.executable, "-I", str(Path(__file__).resolve()),
                    "--child", outer, java, *(Path(value).absolute() for value in sys.argv[2:])], env=ENV, stdin=subprocess.DEVNULL,
                   close_fds=True, timeout=45, check=True)


if __name__ == "__main__":
    main()
