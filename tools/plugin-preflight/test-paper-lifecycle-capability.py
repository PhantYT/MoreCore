"""Exact Paper constructor capability against owned API-shaped interfaces."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

jdk = Path(sys.argv[1]).resolve(strict=True)
suffix = ".exe" if os.name == "nt" else ""
here = Path(__file__).resolve().parent
env = {key: os.environ[key] for key in ("SystemRoot",) if key in os.environ}
with tempfile.TemporaryDirectory(prefix="morecore-paper-constructor-") as directory:
    root = Path(directory)
    source = {
        "io/papermc/paper/plugin/configuration/PluginMeta.java":
            "package io.papermc.paper.plugin.configuration; public interface PluginMeta {}",
        "io/papermc/paper/plugin/provider/classloader/PluginClassLoaderGroup.java":
            "package io.papermc.paper.plugin.provider.classloader; public interface PluginClassLoaderGroup {}",
        "io/papermc/paper/plugin/provider/classloader/ConfiguredPluginClassLoader.java": """
            package io.papermc.paper.plugin.provider.classloader;
            import io.papermc.paper.plugin.configuration.PluginMeta;
            import org.bukkit.plugin.java.JavaPlugin;
            public interface ConfiguredPluginClassLoader extends java.io.Closeable {
                PluginMeta getConfiguration();
                PluginClassLoaderGroup getGroup();
                JavaPlugin getPlugin();
                void init(JavaPlugin plugin);
                Class<?> loadClass(String name, boolean resolve, boolean global, boolean libraries)
                    throws ClassNotFoundException;
            }
        """,
        "io/papermc/paper/plugin/lifecycle/event/LifecycleEventManager.java": """
            package io.papermc.paper.plugin.lifecycle.event;
            public interface LifecycleEventManager { void registerEventHandler(Object handler); }
        """,
        "org/bukkit/UnsafeValues.java": """
            package org.bukkit;
            import org.bukkit.plugin.java.JavaPlugin;
            import io.papermc.paper.plugin.lifecycle.event.LifecycleEventManager;
            import java.util.function.BooleanSupplier;
            public interface UnsafeValues {
                LifecycleEventManager createPluginLifecycleEventManager(JavaPlugin plugin, BooleanSupplier allowed);
                int getDataVersion();
            }
        """,
        "org/bukkit/plugin/java/JavaPlugin.java": """
            package org.bukkit.plugin.java;
            import io.papermc.paper.plugin.provider.classloader.ConfiguredPluginClassLoader;
            import io.papermc.paper.plugin.lifecycle.event.LifecycleEventManager;
            import org.bukkit.UnsafeValues;
            public abstract class JavaPlugin {
                public static UnsafeValues unsafe;
                public final LifecycleEventManager manager;
                protected JavaPlugin() {
                    manager = unsafe.createPluginLifecycleEventManager(this, () -> true);
                    ((ConfiguredPluginClassLoader) getClass().getClassLoader()).init(this);
                }
            }
        """,
        "Fixture.java": "public final class Fixture extends org.bukkit.plugin.java.JavaPlugin {}",
        "Probe.java": """
            import java.net.*;
            import java.io.*;
            import io.papermc.paper.plugin.configuration.PluginMeta;
            import io.papermc.paper.plugin.provider.classloader.*;
            import org.bukkit.UnsafeValues;
            import org.bukkit.plugin.java.JavaPlugin;
            public final class Probe {
                static final class Loader extends URLClassLoader implements ConfiguredPluginClassLoader {
                    private JavaPlugin plugin;
                    Loader(URL archive) { super(new URL[] {archive}, Probe.class.getClassLoader()); }
                    public PluginMeta getConfiguration() { return null; }
                    public PluginClassLoaderGroup getGroup() { return null; }
                    public JavaPlugin getPlugin() { return plugin; }
                    public void init(JavaPlugin owner) {
                        if (plugin != null || owner.getClass().getClassLoader() != this)
                            throw new IllegalArgumentException();
                        plugin = owner;
                    }
                    public Class<?> loadClass(String name, boolean resolve, boolean global, boolean libraries)
                            throws ClassNotFoundException {
                        if (global || libraries) throw new ClassNotFoundException(name);
                        return super.loadClass(name, resolve);
                    }
                }
                public static void main(String[] args) throws Exception {
                    var thread = Thread.currentThread();
                    var old = thread.getContextClassLoader();
                    var archive = new File(args[0]).toURI().toURL();
                    try (var capability = new PaperLifecycleCapability(Probe.class.getClassLoader());
                         var owned = new Loader(archive); var foreign = new Loader(archive)) {
                        JavaPlugin.unsafe = (UnsafeValues) capability.unsafeValues();
                        try { JavaPlugin.unsafe.getDataVersion(); throw new AssertionError(); }
                        catch (UnsupportedOperationException expected) {}
                        capability.begin(owned);
                        thread.setContextClassLoader(foreign);
                        try {
                            foreign.loadClass("Fixture").getConstructor().newInstance();
                            throw new AssertionError("foreign construction accepted");
                        } catch (java.lang.reflect.InvocationTargetException expected) {
                            if (!(expected.getCause() instanceof IllegalStateException)) throw expected;
                        }
                        thread.setContextClassLoader(owned);
                        try {
                            var fixture = (JavaPlugin) owned.loadClass("Fixture").getConstructor().newInstance();
                            if (owned.getPlugin() != fixture) throw new AssertionError("not initialized by loader");
                            capability.seal(fixture);
                            try { fixture.manager.registerEventHandler(new Object()); throw new AssertionError(); }
                            catch (UnsupportedOperationException expected) {}
                            try { JavaPlugin.unsafe.createPluginLifecycleEventManager(fixture, () -> true); throw new AssertionError(); }
                            catch (IllegalStateException expected) {}
                        } finally { thread.setContextClassLoader(old); }
                    } finally { JavaPlugin.unsafe = null; }
                }
            }
        """,
    }
    for path, body in source.items():
        dest = root / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(body, encoding="utf-8")
    main = root / "host"
    plugin = root / "plugin"
    subprocess.run([jdk / "bin" / ("javac" + suffix), "-proc:none", "-d", main,
                    here / "PaperLifecycleCapability.java", *[root / s for s in source if s != "Fixture.java"]],
                   check=True, env=env, timeout=30)
    subprocess.run([jdk / "bin" / ("javac" + suffix), "-proc:none", "-cp", main,
                    "-d", plugin, root / "Fixture.java"], check=True, env=env, timeout=30)
    subprocess.run([jdk / "bin" / ("java" + suffix), "-cp", main, "Probe", plugin],
                   check=True, env=env, timeout=15)
print("PASS Paper constructor capability: exact owned loader, real constructor order and unsupported routes refused.")
