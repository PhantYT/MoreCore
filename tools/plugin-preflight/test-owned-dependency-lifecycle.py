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
    private static boolean active;
    public static void onEnable() {
        active = true;
        System.setProperty("owned.dependency.trace", "provider.enable");
    }
    public static Class<?> api() {
        if (!active) throw new IllegalStateException("dependency not active");
        return Provider.class;
    }
    public static void onDisable() {
        active = false;
        System.setProperty("owned.dependency.trace",
            System.getProperty("owned.dependency.trace") + ",provider.disable");
    }
}
"""

CONSUMER = """
package owned;
public final class Consumer {
    public static Class<?> onEnable(boolean fail) {
        Class<?> dependency = Provider.api();
        System.setProperty("owned.dependency.trace",
            System.getProperty("owned.dependency.trace") + ",consumer.enable");
        if (fail) throw new IllegalStateException("fixed consumer failure");
        return dependency;
    }
    public static void onDisable() {
        Provider.api(); // Must still be live when its dependent stops.
        System.setProperty("owned.dependency.trace",
            System.getProperty("owned.dependency.trace") + ",consumer.disable");
    }
}
"""

HOST = """
import java.lang.reflect.InvocationTargetException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;

public final class OwnedDependencyLifecycle {
    private static final String TRACE = "owned.dependency.trace";

    private static void require(boolean valid) {
        if (!valid) throw new AssertionError(System.getProperty(TRACE));
    }

    private static String cycle(URL provider, URL consumer, boolean fail, boolean missing) throws Exception {
        require(System.getProperty(TRACE) == null);
        ClassLoader platform = ClassLoader.getPlatformClassLoader();
        try (URLClassLoader parent = new URLClassLoader(new URL[] {provider}, platform);
             URLClassLoader child = new URLClassLoader(new URL[] {consumer}, parent)) {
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
            require(Class.forName("owned.Provider", false, child) == dependency);
            var startProvider = dependency.getMethod("onEnable");
            var stopProvider = dependency.getMethod("onDisable");
            var startConsumer = dependent.getMethod("onEnable", boolean.class);
            var stopConsumer = dependent.getMethod("onDisable");
            require(System.getProperty(TRACE) == null);
            startProvider.invoke(null);
            try {
                try {
                    require(startConsumer.invoke(null, fail) == dependency && !fail);
                } catch (InvocationTargetException error) {
                    require(fail && error.getCause() instanceof IllegalStateException
                            && "fixed consumer failure".equals(error.getCause().getMessage()));
                } finally {
                    stopConsumer.invoke(null);
                }
            } finally {
                stopProvider.invoke(null);
            }
            return System.getProperty(TRACE);
        } finally {
            System.clearProperty(TRACE);
        }
    }

    public static void main(String[] args) throws Exception {
        var provider = Path.of("provider.jar").toUri().toURL();
        var consumer = Path.of("consumer.jar").toUri().toURL();
        var missing = Path.of("empty.jar").toUri().toURL();
        String sequence = "provider.enable,consumer.enable,consumer.disable,provider.disable";
        require(cycle(missing, consumer, false, true).equals("missing dependency refused before callback"));
        require(cycle(provider, consumer, false, false).equals(sequence));
        require(cycle(provider, consumer, true, false).equals(sequence));
        require(cycle(provider, consumer, false, false).equals(sequence));
        System.out.println("Owned archive dependency: linkage, missing preflight, reverse unload, failure and reload");
    }
}
"""


def main(jdk):
    with tempfile.TemporaryDirectory(prefix="morecore-owned-pair-") as directory:
        root = Path(directory)
        tools = jdk / "bin"
        env = os.environ.copy()
        for name in ("JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS", "JDK_JAVA_OPTIONS", "JDK_JAVAC_OPTIONS", "CLASSPATH"):
            env.pop(name, None)
        for name, source in [("Provider", PROVIDER), ("Consumer", CONSUMER), ("OwnedDependencyLifecycle", HOST)]:
            (root / f"{name}.java").write_text(source, encoding="utf-8")
        subprocess.run([tools / "javac", "-proc:none", "--release", "17", "-d", "provider-classes",
                        "Provider.java"], cwd=root, env=env, check=True, timeout=20)
        subprocess.run([tools / "javac", "-proc:none", "--release", "17", "-cp", "provider-classes",
                        "-d", "consumer-classes", "Consumer.java"], cwd=root, env=env, check=True, timeout=20)
        subprocess.run([tools / "javac", "-proc:none", "--release", "17", "-d", "host-classes",
                        "OwnedDependencyLifecycle.java"], cwd=root, env=env, check=True, timeout=20)
        for lower, name in [("provider", "Provider"), ("consumer", "Consumer")]:
            entry = f"owned/{name}.class"
            owned_class = root / f"{lower}-classes" / entry
            assert list((root / f"{lower}-classes").rglob("*.class")) == [owned_class]
            with zipfile.ZipFile(root / f"{lower}.jar", "w") as archive:
                archive.write(owned_class, entry)
        with zipfile.ZipFile(root / "empty.jar", "w"):
            pass
        result = subprocess.run([tools / "java", "-cp", "host-classes", "OwnedDependencyLifecycle"],
                                cwd=root, env=env, capture_output=True, text=True, timeout=20, check=True)
        assert not result.stderr, result.stderr
        assert result.stdout.splitlines() == [
            "Owned archive dependency: linkage, missing preflight, reverse unload, failure and reload"
        ]
        print(result.stdout.strip())


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: test-owned-dependency-lifecycle.py <trusted-JDK-home>")
    main(Path(sys.argv[1]).resolve())
