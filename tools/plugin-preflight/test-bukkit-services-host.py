"""Check the clean-room service subset using owned API-shaped classes, no Bukkit JAR."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

jdk = Path(sys.argv[1]).resolve(strict=True)
suffix = ".exe" if os.name == "nt" else ""
here = Path(__file__).resolve().parent
env = {key: os.environ[key] for key in ("SystemRoot",) if key in os.environ}
with tempfile.TemporaryDirectory(prefix="morecore-bukkit-services-") as directory:
    root = Path(directory)
    package = root / "org/bukkit/plugin"
    package.mkdir(parents=True)
    for name, body in {
        "Plugin": "public interface Plugin {}",
        "ServicePriority": "public enum ServicePriority { Lowest, Low, Normal, High, Highest }",
        "RegisteredServiceProvider": """
            public record RegisteredServiceProvider<T>(Class<T> service, T provider,
                ServicePriority priority, Plugin plugin) {
                public T getProvider() { return provider; }
            }
        """,
        "ServicesManager": """
            public interface ServicesManager {
                <T> void register(Class<T> type, T provider, Plugin plugin, ServicePriority priority);
                void unregisterAll(Plugin plugin);
                void unregister(Class<?> type, Object provider);
                <T> RegisteredServiceProvider<T> getRegistration(Class<T> type);
                <T> java.util.Collection<RegisteredServiceProvider<T>> getRegistrations(Class<T> type);
                <T> T load(Class<T> type);
                java.util.Collection<Class<?>> getKnownServices();
            }
        """,
    }.items():
        (package / f"{name}.java").write_text("package org.bukkit.plugin; " + body, encoding="utf-8")
    probe = root / "Probe.java"
    probe.write_text("""
        import org.bukkit.plugin.*;
        public final class Probe {
            private static void requires(boolean value) {
                if (!value) throw new AssertionError();
            }
            public static void main(String[] args) throws Exception {
                var host = new BukkitServicesHost(Probe.class.getClassLoader());
                Plugin a = new Plugin() {}, b = new Plugin() {};
                var first = (ServicesManager) host.admit(a);
                var second = (ServicesManager) host.admit(b);
                requires(first.getRegistrations(String.class).isEmpty());
                first.register(String.class, "fallback", a, ServicePriority.Low);
                second.register(String.class, "winner", b, ServicePriority.Highest);
                requires(first.load(String.class).equals("winner"));
                // Retaining the proxy alone is not permission to call it.
                var thread = Thread.currentThread();
                var previous = thread.getContextClassLoader();
                thread.setContextClassLoader(new ClassLoader(previous) {});
                try {
                    try { first.load(String.class); throw new AssertionError(); }
                    catch (IllegalStateException expected) {}
                    try { second.unregisterAll(b); throw new AssertionError(); }
                    catch (IllegalStateException expected) {}
                } finally { thread.setContextClassLoader(previous); }
                var failures = new java.util.concurrent.atomic.AtomicReference<Throwable>();
                var foreign = new Thread(() -> {
                    try {
                        try { first.getRegistration(String.class); throw new AssertionError(); }
                        catch (IllegalStateException expected) {}
                        try { second.register(String.class, "foreign-thread", b, ServicePriority.Highest); throw new AssertionError(); }
                        catch (IllegalStateException expected) {}
                        try { host.retire(b); throw new AssertionError(); }
                        catch (IllegalStateException expected) {}
                        try { host.admit(new Plugin() {}); throw new AssertionError(); }
                        catch (IllegalStateException expected) {}
                    } catch (Throwable failure) { failures.set(failure); }
                });
                foreign.setContextClassLoader(previous);
                foreign.start();
                foreign.join();
                requires(failures.get() == null);
                requires(first.load(String.class).equals("winner"));
                requires(first.getRegistrations(String.class).size() == 2);
                requires(first.getRegistration(String.class).getProvider().equals("winner"));
                requires(first.getRegistrations(String.class).stream().map(r -> r.getProvider()).toList()
                    .equals(java.util.List.of("winner", "fallback")));
                try { first.unregisterAll(b); throw new AssertionError(); }
                catch (IllegalArgumentException expected) {}
                try { first.register(String.class, "foreign", b, ServicePriority.High); throw new AssertionError(); }
                catch (IllegalArgumentException expected) {}
                try { second.getKnownServices(); throw new AssertionError(); }
                catch (UnsupportedOperationException expected) {}
                first.unregister(String.class, "winner");
                requires(first.load(String.class).equals("winner"));
                second.unregister(String.class, new String("winner")); // equals() is insufficient.
                requires(first.load(String.class).equals("winner"));
                second.unregister(Object.class, "winner");
                requires(first.load(String.class).equals("winner"));
                second.unregister(String.class, "winner");
                second.unregister(String.class, "winner");
                requires(first.load(String.class).equals("fallback"));
                second.register(String.class, "winner", b, ServicePriority.Highest);
                host.retire(b);
                requires(first.load(String.class).equals("fallback"));
                try { second.load(String.class); throw new AssertionError(); }
                catch (IllegalStateException expected) {}
                var fresh = (ServicesManager) host.admit(b);
                try { second.load(String.class); throw new AssertionError(); }
                catch (IllegalStateException expected) {}
                try { second.register(String.class, "stale", b, ServicePriority.Highest); throw new AssertionError(); }
                catch (IllegalStateException expected) {}
                requires(first.load(String.class).equals("fallback"));
                fresh.register(String.class, "fresh", b, ServicePriority.High);
                requires(first.load(String.class).equals("fresh"));
                host.retire(b);
                requires(first.load(String.class).equals("fallback"));
                first.unregisterAll(a);
                requires(first.getRegistration(String.class) == null);
            }
        }
        """, encoding="utf-8")
    subprocess.run([jdk / "bin" / ("javac" + suffix), "-proc:none", "-d", root,
                    here / "BukkitServicesHost.java", probe, *sorted(package.glob("*.java"))],
                   check=True, env=env, timeout=30)
    subprocess.run([jdk / "bin" / ("java" + suffix), "-cp", root, "Probe"],
                   check=True, env=env, timeout=15)
print("PASS Bukkit service ABI subset on owned API-shaped types: register, query, priority and owner revocation.")
print("PASS retained Bukkit service views refuse ambient loader and foreign thread; host owner remains usable.")
