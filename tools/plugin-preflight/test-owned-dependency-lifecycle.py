"""One fixed provider/consumer archive pair; never open a caller-supplied JAR."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile


PROVIDER = """
package owned;
public final class Provider {
    static {
        var key = "owned.dependency.initialization";
        System.setProperty(key, System.getProperty(key, "") + "provider.init,");
    }
    private static boolean active;
    public static Provider newFixtureEvent() {
        api();
        return new Provider();
    }
    public static void onEnable(boolean fail) {
        if (active) throw new IllegalStateException("dependency already active");
        active = true;
        System.setProperty("owned.dependency.trace", "provider.enable");
        if (fail) throw new IllegalStateException("fixed provider failure");
    }
    public static Class<?> api() {
        if (!active) throw new IllegalStateException("dependency not active");
        return Provider.class;
    }
    public static void onDisable() {
        if (!active) throw new IllegalStateException("duplicate provider teardown");
        active = false;
        System.setProperty("owned.dependency.trace",
            System.getProperty("owned.dependency.trace") + ",provider.disable");
    }
    public static void onDisableFailing() {
        onDisable();
        throw new IllegalStateException("fixed provider teardown failure");
    }
}
"""

CONSUMER = """
package owned;
public final class Consumer {
    private static boolean listenerActive;
    public static boolean onFixtureEvent(Provider event) {
        if (!listenerActive) throw new IllegalStateException("listener inactive");
        return event.getClass() == Provider.api();
    }
    static {
        var key = "owned.dependency.initialization";
        System.setProperty(key, System.getProperty(key, "") + "consumer.init,");
    }
    public static Class<?> onEnable(boolean fail) {
        Class<?> dependency = Provider.api();
        System.setProperty("owned.dependency.trace",
            System.getProperty("owned.dependency.trace") + ",consumer.enable");
        if (fail) throw new IllegalStateException("fixed consumer failure");
        listenerActive = true;
        return dependency;
    }
    public static boolean onEnableIsolated() throws Exception {
        if (!"provider.enable".equals(System.getProperty("owned.dependency.trace")))
            throw new IllegalStateException("dependency did not start first");
        try {
            Class.forName("owned.Provider", false, Consumer.class.getClassLoader());
            return false;
        } catch (ClassNotFoundException expected) {
            System.setProperty("owned.dependency.trace", "provider.enable,consumer.enable");
            return true;
        }
    }
    public static void onDisableIsolated() {
        if (!"provider.enable,consumer.enable".equals(System.getProperty("owned.dependency.trace")))
            throw new IllegalStateException("unexpected isolated shutdown order");
        System.setProperty("owned.dependency.trace", "provider.enable,consumer.enable,consumer.disable");
    }
    public static void onDisable() {
        Provider.api(); // Must still be live when its dependent stops.
        listenerActive = false;
        System.setProperty("owned.dependency.trace",
            System.getProperty("owned.dependency.trace") + ",consumer.disable");
    }
    public static void onDisableFailing() {
        onDisable();
        throw new IllegalStateException("fixed consumer teardown failure");
    }

}
"""

HOST = """
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import java.lang.reflect.InvocationTargetException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Files;
import java.nio.file.Path;

public final class OwnedDependencyLifecycle {
    private static final String TRACE = "owned.dependency.trace";
    private static final String INIT = "owned.dependency.initialization";

    private static void require(boolean valid) {
        if (!valid) throw new AssertionError(System.getProperty(TRACE));
    }

    private static boolean startProvider(java.lang.reflect.Method method, boolean fail) throws Exception {
        try {
            method.invoke(null, fail);
            require(!fail);
            return true;
        } catch (InvocationTargetException error) {
            require(fail && error.getCause() instanceof IllegalStateException
                    && "fixed provider failure".equals(error.getCause().getMessage()));
            return false;
        }
    }

    private static String cycle(URL provider, URL consumer, boolean failProvider, boolean fail, boolean missing,
                                boolean joinClasspath) throws Exception {
        require(System.getProperty(TRACE) == null);
        ClassLoader platform = ClassLoader.getPlatformClassLoader();
        try (URLClassLoader parent = new URLClassLoader(new URL[] {provider}, platform);
             URLClassLoader child = new URLClassLoader(new URL[] {consumer}, joinClasspath ? parent : platform)) {
            Class<?> dependency;
            try {
                dependency = Class.forName("owned.Provider", false, parent);
            } catch (ClassNotFoundException unavailable) {
                require(missing && System.getProperty(TRACE) == null);
                return "missing dependency refused before callback";
            }
            require(!missing);
            Class<?> dependent = Class.forName("owned.Consumer", false, child);
            require(dependency.getClassLoader() == parent && dependent.getClassLoader() == child);
            if (!joinClasspath) {
                require(!fail);
                try {
                    Class.forName("owned.Provider", false, child);
                    throw new AssertionError("an order edge must not grant class visibility");
                } catch (ClassNotFoundException expected) {
                    require(System.getProperty(TRACE) == null);
                }
                var start = dependency.getMethod("onEnable", boolean.class);
                var stop = dependency.getMethod("onDisable");
                // Resolve only the declared lifecycle signatures. Bulk reflection
                // would also resolve the event parameter from the absent parent API.
                var lookup = MethodHandles.publicLookup();
                var enter = lookup.findStatic(dependent, "onEnableIsolated", MethodType.methodType(boolean.class));
                var exit = lookup.findStatic(dependent, "onDisableIsolated", MethodType.methodType(void.class));
                require(System.getProperty(TRACE) == null);
                try {
                    if (startProvider(start, failProvider)) {
                        try {
                            require((boolean) enter.invokeExact());
                            exit.invokeExact();
                        } catch (Throwable failure) {
                            throw new AssertionError("isolated lifecycle", failure);
                        }
                    }
                } finally {
                    stop.invoke(null);
                }
                return System.getProperty(TRACE);
            }
            require(Class.forName("owned.Provider", false, child) == dependency);
            var startProvider = dependency.getMethod("onEnable", boolean.class);
            var stopProvider = dependency.getMethod("onDisable");
            var startConsumer = dependent.getMethod("onEnable", boolean.class);
            var stopConsumer = dependent.getMethod("onDisable");
            require(System.getProperty(TRACE) == null && System.getProperty(INIT) == null);
            try {
                if (startProvider(startProvider, failProvider)) {
                    require("provider.init,".equals(System.getProperty(INIT)));
                    try {
                        require(startConsumer.invoke(null, fail) == dependency && !fail);
                    } catch (InvocationTargetException error) {
                        require(fail && error.getCause() instanceof IllegalStateException
                                && "fixed consumer failure".equals(error.getCause().getMessage()));
                    } finally {
                        require("provider.init,consumer.init,".equals(System.getProperty(INIT)));
                        stopConsumer.invoke(null);
                    }
                }
            } finally {
                stopProvider.invoke(null);
            }
            return System.getProperty(TRACE);
        } finally {
            System.clearProperty(INIT);
            System.clearProperty(TRACE);
        }
    }

    private static void verifyExceptionalShutdown(URL provider, URL consumer, boolean failProviderCleanup) throws Exception {
        require(System.getProperty(TRACE) == null);
        ClassLoader platform = ClassLoader.getPlatformClassLoader();
        try (URLClassLoader parent = new URLClassLoader(new URL[] {provider}, platform);
             URLClassLoader child = new URLClassLoader(new URL[] {consumer}, parent)) {
            var dependency = Class.forName("owned.Provider", false, parent);
            var dependent = Class.forName("owned.Consumer", false, child);
            require(startProvider(dependency.getMethod("onEnable", boolean.class), false));
            var disableProvider = dependency.getMethod(failProviderCleanup ? "onDisableFailing" : "onDisable");
            try {
                dependent.getMethod("onEnable", boolean.class).invoke(null, true);
                throw new AssertionError("consumer did not fail");
            } catch (InvocationTargetException startFailure) {
                try {
                    dependent.getMethod("onDisableFailing").invoke(null);
                    throw new AssertionError("consumer shutdown did not fail");
                } catch (InvocationTargetException stopFailure) {
                    startFailure.addSuppressed(stopFailure.getCause());
                } finally {
                    try {
                        disableProvider.invoke(null);
                        require(!failProviderCleanup);
                    } catch (InvocationTargetException stopFailure) {
                        require(failProviderCleanup);
                        startFailure.addSuppressed(stopFailure.getCause());
                    }
                }
                require("fixed consumer failure".equals(startFailure.getCause().getMessage()));
                var suppressed = startFailure.getSuppressed();
                require(suppressed.length == (failProviderCleanup ? 2 : 1)
                        && "fixed consumer teardown failure".equals(suppressed[0].getMessage()));
                if (failProviderCleanup) {
                    require("fixed provider teardown failure".equals(suppressed[1].getMessage()));
                }
            }
            require("provider.enable,consumer.enable,consumer.disable,provider.disable"
                    .equals(System.getProperty(TRACE)));
        } finally {
            System.clearProperty(INIT);
            System.clearProperty(TRACE);
        }
    }

    // Resources on a declared classpath edge are visible to the dependent,
    // but an order-only edge does not lend that resource namespace.
    private static void verifyResourceVisibility(URL provider, URL consumer) throws Exception {
        final String resource = "owned/dependency.fixture";
        final String consumerResource = "owned/consumer.fixture";
        ClassLoader platform = ClassLoader.getPlatformClassLoader();
        try (URLClassLoader parent = new URLClassLoader(new URL[] {provider}, platform);
             URLClassLoader joined = new URLClassLoader(new URL[] {consumer}, parent);
             URLClassLoader orderedOnly = new URLClassLoader(new URL[] {consumer}, platform)) {
            require(platform.getResource(resource) == null && parent.getResource(consumerResource) == null);
            require(orderedOnly.getResource("owned/provider.fixture") == null
                    && joined.getResource("owned/provider.fixture") != null);
            require(orderedOnly.getResource(consumerResource) != null);
            // The joined child also contains a same-name resource; its explicitly
            // linked parent must win a single lookup, with both candidates stable.
            var entries = java.util.Collections.list(joined.getResources(resource));
            require(entries.size() == 2 && entries.get(0).equals(parent.getResource(resource))
                    && entries.get(1).equals(joined.findResource(resource)));
            try (var stream = joined.getResourceAsStream(resource)) {
                require(stream != null && new String(stream.readNBytes(32),
                    java.nio.charset.StandardCharsets.UTF_8).equals("provider fixture"));
            }
            try (var stream = orderedOnly.getResourceAsStream(consumerResource)) {
                require(stream != null && new String(stream.readNBytes(32),
                    java.nio.charset.StandardCharsets.UTF_8).equals("consumer private"));
            }
            require(System.getProperty(INIT) == null && System.getProperty(TRACE) == null);
        }
    }

    private static void verifyListenerIdentity(URL provider, URL consumer) throws Exception {
        ClassLoader platform = ClassLoader.getPlatformClassLoader();
        try (URLClassLoader parent = new URLClassLoader(new URL[] {provider}, platform);
             URLClassLoader child = new URLClassLoader(new URL[] {consumer}, parent);
             URLClassLoader foreign = new URLClassLoader(new URL[] {provider}, platform)) {
            var eventType = Class.forName("owned.Provider", false, parent);
            var foreignType = Class.forName("owned.Provider", false, foreign);
            var listener = Class.forName("owned.Consumer", false, child);
            require(eventType != foreignType && eventType.getName().equals(foreignType.getName()));
            var callback = listener.getMethod("onFixtureEvent", eventType);
            require(callback.getReturnType() == boolean.class && System.getProperty(INIT) == null);
            try {
                listener.getMethod("onFixtureEvent", foreignType);
                throw new AssertionError("foreign loader matched listener signature");
            } catch (NoSuchMethodException expected) {
                require(System.getProperty(INIT) == null);
            }
            require(startProvider(eventType.getMethod("onEnable", boolean.class), false));
            try {
                var event = eventType.getMethod("newFixtureEvent").invoke(null);
                listener.getMethod("onEnable", boolean.class).invoke(null, false);
                try {
                    require(callback.invoke(null, event).equals(true));
                } finally {
                    listener.getMethod("onDisable").invoke(null);
                }
                try {
                    callback.invoke(null, event);
                    throw new AssertionError("disabled listener accepted an event");
                } catch (InvocationTargetException expected) {
                    require("listener inactive".equals(expected.getCause().getMessage()));
                }
            } finally {
                eventType.getMethod("onDisable").invoke(null);
            }
        } finally {
            System.clearProperty(INIT);
            System.clearProperty(TRACE);
        }
    }

    private static void verifyReloadRevokesCachedListener(URL provider, URL consumer) throws Exception {
        ClassLoader platform = ClassLoader.getPlatformClassLoader();
        Class<?> oldType;
        Object oldEvent;
        java.lang.reflect.Method cached;
        try (URLClassLoader parent = new URLClassLoader(new URL[] {provider}, platform);
             URLClassLoader child = new URLClassLoader(new URL[] {consumer}, parent)) {
            oldType = Class.forName("owned.Provider", false, parent);
            var oldListener = Class.forName("owned.Consumer", false, child);
            cached = oldListener.getMethod("onFixtureEvent", oldType);
            require(System.getProperty(INIT) == null && System.getProperty(TRACE) == null);
            require(startProvider(oldType.getMethod("onEnable", boolean.class), false));
            try {
                oldListener.getMethod("onEnable", boolean.class).invoke(null, false);
                try {
                    oldEvent = oldType.getMethod("newFixtureEvent").invoke(null);
                    require(cached.invoke(null, oldEvent).equals(true));
                } finally {
                    oldListener.getMethod("onDisable").invoke(null);
                }
            } finally {
                oldType.getMethod("onDisable").invoke(null);
            }
        } finally {
            System.clearProperty(INIT);
            System.clearProperty(TRACE);
        }

        // Reopening identical archive bytes does not revive an old callback or its event type.
        try (URLClassLoader parent = new URLClassLoader(new URL[] {provider}, platform);
             URLClassLoader child = new URLClassLoader(new URL[] {consumer}, parent)) {
            var freshType = Class.forName("owned.Provider", false, parent);
            var listener = Class.forName("owned.Consumer", false, child);
            var callback = listener.getMethod("onFixtureEvent", freshType);
            require(freshType.getName().equals(oldType.getName()) && freshType != oldType);
            require(listener != cached.getDeclaringClass());
            require(System.getProperty(INIT) == null && System.getProperty(TRACE) == null);
            require(startProvider(freshType.getMethod("onEnable", boolean.class), false));
            try {
                listener.getMethod("onEnable", boolean.class).invoke(null, false);
                try {
                    var freshEvent = freshType.getMethod("newFixtureEvent").invoke(null);
                    try {
                        callback.invoke(null, oldEvent);
                        throw new AssertionError("fresh listener accepted an event from a closed loader");
                    } catch (IllegalArgumentException expected) {
                        require(!freshType.isInstance(oldEvent));
                    }
                    try {
                        cached.invoke(null, oldEvent);
                        throw new AssertionError("cached callback revived after reload");
                    } catch (InvocationTargetException expected) {
                        require(expected.getCause() instanceof IllegalStateException
                                && "listener inactive".equals(expected.getCause().getMessage()));
                    }
                    require(callback.invoke(null, freshEvent).equals(true));
                } finally {
                    listener.getMethod("onDisable").invoke(null);
                }
            } finally {
                freshType.getMethod("onDisable").invoke(null);
            }
        } finally {
            System.clearProperty(INIT);
            System.clearProperty(TRACE);
        }
    }

    private static void verify(Path directory) throws Exception {
        var provider = directory.resolve("provider.jar").toUri().toURL();
        var consumer = directory.resolve("consumer.jar").toUri().toURL();
        var missing = directory.resolve("empty.jar").toUri().toURL();
        String sequence = "provider.enable,consumer.enable,consumer.disable,provider.disable";
        require(cycle(missing, consumer, false, false, true, true).equals("missing dependency refused before callback"));
        require(cycle(provider, consumer, false, false, false, true).equals(sequence));
        require(cycle(provider, consumer, false, true, false, true).equals(sequence));
        require(cycle(provider, consumer, true, false, false, true).equals("provider.enable,provider.disable"));
        require(cycle(provider, consumer, true, false, false, false).equals("provider.enable,provider.disable"));
        require(cycle(provider, consumer, false, false, false, false).equals(sequence));
        verifyExceptionalShutdown(provider, consumer, false);
        verifyExceptionalShutdown(provider, consumer, true);
        verifyListenerIdentity(provider, consumer);
        verifyResourceVisibility(provider, consumer);
        verifyReloadRevokesCachedListener(provider, consumer);
        require(cycle(provider, consumer, false, false, false, true).equals(sequence));
    }

    /** Only the generated fixture bytes are available to the native caller. */
    public static int runEmbedded(byte[] provider, byte[] consumer, byte[] empty) throws Exception {
        byte[][] data = {provider, consumer, empty};
        for (byte[] bytes : data) require(bytes != null && bytes.length > 0 && bytes.length <= 8192);
        Path directory = Files.createTempDirectory(Path.of("."), "owned-dependency-");
        Path[] archives = {directory.resolve("provider.jar"), directory.resolve("consumer.jar"),
                           directory.resolve("empty.jar")};
        try {
            for (int i = 0; i < archives.length; ++i) Files.write(archives[i], data[i]);
            verify(directory);
        } finally {
            // Delete after every cycle's loaders closed, including failed starts.
            for (Path archive : archives) Files.deleteIfExists(archive);
            Files.delete(directory);
        }
        require(Files.notExists(directory) && System.getProperty(TRACE) == null && System.getProperty(INIT) == null);
        return 7;
    }

    public static void main(String[] args) throws Exception {
        require(args.length == 0);
        verify(Path.of("."));
        System.out.println("Owned archive dependency: linkage, isolated classpath, missing preflight, provider/consumer failure cleanup, ordered dual teardown failures and reload");
        System.out.println("Owned archive dependency preflight: class lookup and callback inspection do not initialize either plugin");
        System.out.println("Owned archive resources: declared classpath visibility, shadow order and order-only isolation passed");
    }
}
"""


def clean_environment():
    env = os.environ.copy()
    for name in ("JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS", "JDK_JAVA_OPTIONS", "JDK_JAVAC_OPTIONS", "CLASSPATH"):
        env.pop(name, None)
    return env


def build_owned_archives(root, jdk, run=subprocess.run, env=None):
    root.mkdir(exist_ok=True)
    tools = jdk / "bin"
    if env is None:
        env = clean_environment()
    for name, source in [("Provider", PROVIDER), ("Consumer", CONSUMER), ("OwnedDependencyLifecycle", HOST)]:
        (root / f"{name}.java").write_text(source, encoding="utf-8")
    run([tools / "javac", "-proc:none", "--release", "17", "-d", "provider-classes",
                    "Provider.java"], cwd=root, env=env, check=True, timeout=20)
    run([tools / "javac", "-proc:none", "--release", "17", "-cp", "provider-classes",
                    "-d", "consumer-classes", "Consumer.java"], cwd=root, env=env, check=True, timeout=20)
    run([tools / "javac", "-proc:none", "-g:none", "--release", "17", "-d", "host-classes",
                    "OwnedDependencyLifecycle.java"], cwd=root, env=env, check=True, timeout=20)
    for lower, name in [("provider", "Provider"), ("consumer", "Consumer")]:
        entry = f"owned/{name}.class"
        owned_class = root / f"{lower}-classes" / entry
        assert list((root / f"{lower}-classes").rglob("*.class")) == [owned_class]
        with zipfile.ZipFile(root / f"{lower}.jar", "w") as archive:
            archive.write(owned_class, entry)
            archive.writestr("owned/dependency.fixture", f"{lower} fixture")
            archive.writestr(f"owned/{lower}.fixture", f"{lower} private")
    with zipfile.ZipFile(root / "empty.jar", "w"):
        pass
    return ((root / "host-classes/OwnedDependencyLifecycle.class").read_bytes(),
            *(root.joinpath(f"{name}.jar").read_bytes() for name in ("provider", "consumer", "empty")))


def main(jdk):
    with tempfile.TemporaryDirectory(prefix="morecore-owned-pair-") as directory:
        root = Path(directory)
        tools = jdk / "bin"
        build_owned_archives(root, jdk)
        result = subprocess.run([tools / "java", "-cp", "host-classes", "OwnedDependencyLifecycle"],
                                cwd=root, env=clean_environment(), capture_output=True, text=True, timeout=20, check=True)
        assert not result.stderr, result.stderr
        assert result.stdout.splitlines() == [
            "Owned archive dependency: linkage, isolated classpath, missing preflight, provider/consumer failure cleanup, ordered dual teardown failures and reload",
            "Owned archive dependency preflight: class lookup and callback inspection do not initialize either plugin",
            "Owned archive resources: declared classpath visibility, shadow order and order-only isolation passed"
        ]
        print(result.stdout.strip())


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: test-owned-dependency-lifecycle.py <trusted-JDK-home>")
    main(Path(sys.argv[1]).resolve())
