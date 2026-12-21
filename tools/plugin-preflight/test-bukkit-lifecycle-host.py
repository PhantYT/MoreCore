"""Owned API-shaped proof for the initialized-instance lifecycle adapter."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

jdk = Path(sys.argv[1]).resolve(strict=True)
suffix = ".exe" if os.name == "nt" else ""
here = Path(__file__).resolve().parent
env = {key: os.environ[key] for key in ("SystemRoot",) if key in os.environ}
with tempfile.TemporaryDirectory(prefix="morecore-bukkit-lifecycle-") as directory:
    root = Path(directory)
    source = {
        "org/bukkit/Server.java": "package org.bukkit; public interface Server {}",
        "org/bukkit/plugin/PluginDescriptionFile.java": """
            package org.bukkit.plugin; public final class PluginDescriptionFile {}
        """,
        "org/bukkit/plugin/java/JavaPlugin.java": """
            package org.bukkit.plugin.java;
            import java.io.File;
            import org.bukkit.Server;
            import org.bukkit.plugin.PluginDescriptionFile;
            public abstract class JavaPlugin {
                private final Server server;
                private final PluginDescriptionFile metadata;
                private final File folder;
                private boolean enabled;
                protected JavaPlugin(Server server, PluginDescriptionFile metadata, File folder) {
                    this.server = server; this.metadata = metadata; this.folder = folder;
                }
                public final Server getServer() { return server; }
                public final PluginDescriptionFile getDescription() { return metadata; }
                public final File getDataFolder() { return folder; }
                public final boolean isEnabled() { return enabled; }
                public void onLoad() {}
                public void onEnable() {}
                public void onDisable() {}
                public final void setEnabled(boolean ready) {
                    if (enabled == ready) return;
                    enabled = ready;
                    if (ready) onEnable(); else onDisable();
                }
            }
        """,
        "Fixture.java": """
            import org.bukkit.Server;
            import org.bukkit.plugin.PluginDescriptionFile;
            import org.bukkit.plugin.java.JavaPlugin;
            import java.io.File;
            import java.util.List;
            public final class Fixture extends JavaPlugin {
                private final List<String> events;
                private final boolean failEnable;
                private final boolean failDisable;
                public Fixture(Server server, PluginDescriptionFile metadata, File folder,
                               List<String> events, boolean failEnable, boolean failDisable) {
                    super(server, metadata, folder);
                    this.events = events;
                    this.failEnable = failEnable;
                    this.failDisable = failDisable;
                }
                private void check(boolean enabled) {
                    if (isEnabled() != enabled || Thread.currentThread().getContextClassLoader() != getClass().getClassLoader())
                        throw new AssertionError("lifecycle enabled flag or owner scope");
                }
                public void onLoad() { check(false); events.add("load"); }
                public void onEnable() {
                    check(true); events.add("enable");
                    if (failEnable) throw new IllegalStateException("fixed enable failure");
                }
                public void onDisable() {
                    check(false); events.add("disable");
                    if (failDisable) throw new IllegalStateException("fixed disable failure");
                }
            }
        """,
        "Probe.java": """
            import org.bukkit.Server;
            import org.bukkit.plugin.PluginDescriptionFile;
            import java.net.URL;
            import java.net.URLClassLoader;
            import java.io.File;
            import java.lang.reflect.InvocationTargetException;
            import java.util.*;
            public final class Probe {
                static void require(boolean value) {
                    if (!value) throw new AssertionError();
                }
                public static void main(String[] args) throws Exception {
                    var thread = Thread.currentThread();
                    var original = thread.getContextClassLoader();
                    var host = new BukkitLifecycleHost(Probe.class.getClassLoader());
                    try (var owner = new URLClassLoader(new URL[] {new File(args[0]).toURI().toURL()}, Probe.class.getClassLoader())) {
                        var factory = owner.loadClass("Fixture").getConstructor(Server.class, PluginDescriptionFile.class,
                            File.class, List.class, boolean.class, boolean.class);
                        var server = new Server() {};
                        var description = new PluginDescriptionFile();
                        var folder = new File(args[0]).getAbsoluteFile();
                        var events = new ArrayList<String>();
                        var scopes = new BukkitLifecycleHost.Scope() {
                            public void stage(Object plugin) { events.add("stage"); }
                            public void publish(Object plugin) { events.add("publish"); }
                            public void revoke(Object plugin) { events.add("revoke"); }
                        };
                        var first = factory.newInstance(server, description, folder, events, false, false);
                        try {
                            host.bind(first, owner, new Server() {}, description, folder, scopes);
                            throw new AssertionError("foreign server");
                        } catch (IllegalArgumentException expected) {}
                        try {
                            host.bind(first, owner, server, new PluginDescriptionFile(), folder, scopes);
                            throw new AssertionError("foreign description");
                        } catch (IllegalArgumentException expected) {}
                        require(events.isEmpty());
                        var session = host.bind(first, owner, server, description, folder, scopes);
                        session.start();
                        session.stop();
                        session.stop();
                        require(events.equals(List.of("stage", "load", "enable", "publish", "revoke", "disable")));
                        require(thread.getContextClassLoader() == original);
                        events.clear();
                        var failing = factory.newInstance(server, description, folder, events, true, false);
                        try {
                            host.bind(failing, owner, server, description, folder, scopes).start();
                            throw new AssertionError("enable did not fail");
                        } catch (InvocationTargetException expected) {
                            require(expected.getCause() instanceof IllegalStateException);
                        }
                        require(events.equals(List.of("stage", "load", "enable", "revoke", "disable")));
                        require(thread.getContextClassLoader() == original);
                        events.clear();
                        var brokenPublish = new IllegalStateException("fixed publish failure");
                        var brokenRevoke = new IllegalStateException("fixed revoke failure");
                        var brokenScopes = new BukkitLifecycleHost.Scope() {
                            public void stage(Object plugin) { scopes.stage(plugin); }
                            public void publish(Object plugin) {
                                scopes.publish(plugin);
                                throw brokenPublish;
                            }
                            public void revoke(Object plugin) {
                                scopes.revoke(plugin);
                                throw brokenRevoke;
                            }
                        };
                        var failingCleanup = factory.newInstance(server, description, folder, events, false, true);
                        var brokenSession = host.bind(failingCleanup, owner, server, description, folder, brokenScopes);
                        try {
                            brokenSession.start();
                            throw new AssertionError("publish did not fail");
                        } catch (IllegalStateException expected) {
                            require(expected == brokenPublish);
                            require(Arrays.equals(expected.getSuppressed(), new Throwable[] {brokenRevoke}));
                            var cleanup = brokenRevoke.getSuppressed();
                            require(cleanup.length == 1 && cleanup[0] instanceof InvocationTargetException);
                            require(cleanup[0].getCause() instanceof IllegalStateException &&
                                "fixed disable failure".equals(cleanup[0].getCause().getMessage()));
                        }
                        brokenSession.stop(); // Even failed teardown is single-shot.
                        require(events.equals(List.of("stage", "load", "enable", "publish", "revoke", "disable")));
                        require(thread.getContextClassLoader() == original);
                        events.clear();
                        var replacement = factory.newInstance(server, description, folder, events, false, false);
                        var next = host.bind(replacement, owner, server, description, folder, scopes);
                        next.start();
                        next.stop();
                        require(events.equals(List.of("stage", "load", "enable", "publish", "revoke", "disable")));
                    }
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
                    here / "BukkitLifecycleHost.java", *[root / s for s in source if s != "Fixture.java"]],
                   check=True, env=env, timeout=30)
    subprocess.run([jdk / "bin" / ("javac" + suffix), "-proc:none", "-cp", main,
                    "-d", plugin, root / "Fixture.java"], check=True, env=env, timeout=30)
    subprocess.run([jdk / "bin" / ("java" + suffix), "-cp", main, "Probe", plugin],
                   check=True, env=env, timeout=15)
print("PASS initialized JavaPlugin ABI subset: exact server binding, enabled flags, rollback and loader restoration.")
