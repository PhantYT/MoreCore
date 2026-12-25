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
        "org/bukkit/plugin/Plugin.java": "package org.bukkit.plugin; public interface Plugin {}",
        "org/bukkit/command/CommandSender.java": """
            package org.bukkit.command;
            public interface CommandSender {
                boolean hasPermission(String permission);
                void sendMessage(String message);
            }
        """,
        "org/bukkit/command/PluginCommand.java": """
            package org.bukkit.command;
            import org.bukkit.plugin.Plugin;
            public final class PluginCommand {
                public interface Executor { boolean run(CommandSender sender, String label, String[] args); }
                private final Plugin owner;
                private Executor executor;
                protected PluginCommand(String label, Plugin owner) { this.owner = owner; }
                public Plugin getPlugin() { return owner; }
                public void setPermission(String permission) {}
                public void setExecutor(Executor executor) { this.executor = executor; }
                public boolean execute(CommandSender sender, String label, String[] args) {
                    return executor.run(sender, label, args);
                }
            }
        """,
        "org/bukkit/Server.java": "package org.bukkit; public interface Server {}",
        "org/bukkit/plugin/PluginDescriptionFile.java": """
            package org.bukkit.plugin; public final class PluginDescriptionFile {}
        """,
        "org/bukkit/plugin/java/JavaPlugin.java": """
            package org.bukkit.plugin.java;
            import java.io.File;
            import org.bukkit.Server;
            import org.bukkit.plugin.PluginDescriptionFile;
            public abstract class JavaPlugin implements org.bukkit.plugin.Plugin {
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
                private boolean reenableOnDisable;
                public void reenableOnDisable() { reenableOnDisable = true; }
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
                    if (reenableOnDisable) setEnabled(true);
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
            import org.bukkit.command.*;
            public final class Probe {
                static void require(boolean value) {
                    if (!value) throw new AssertionError();
                }
                static void commandRollback(BukkitLifecycleHost host, Object failed, Object replacement,
                                            ClassLoader owner, Server server, PluginDescriptionFile description,
                                            File folder, List<String> events) throws ReflectiveOperationException {
                    var commands = new BukkitCommandsHost(Probe.class.getClassLoader());
                    String label = "fixture-info";
                    String[] input = {"exact"};
                    CommandSender op = new CommandSender() {
                        public boolean hasPermission(String permission) { return permission.equals("fixture.info"); }
                        public void sendMessage(String message) { throw new AssertionError(message); }
                    };
                    var unknown = BukkitCommandsHost.Result.UNKNOWN;
                    var handled = BukkitCommandsHost.Result.HANDLED;
                    var calls = new ArrayList<Object>();
                    var publicationFailure = new IllegalStateException("fixed downstream publish failure");
                    var routes = new BukkitLifecycleHost.Scope() {
                        public void stage(Object plugin) {
                            try {
                                commands.stage(plugin, List.of(new BukkitCommandsHost.Declaration(label, "fixture.info", true)));
                                require(commands.dispatch(op, label, input) == unknown);
                                var thread = Thread.currentThread();
                                var before = thread.getContextClassLoader();
                                thread.setContextClassLoader(owner);
                                try {
                                    var route = (PluginCommand) commands.forOwner(plugin, label);
                                    require(route.getPlugin() == plugin);
                                    route.setExecutor((source, invoked, argv) -> {
                                        require(source == op && invoked.equals(label) &&
                                            Arrays.equals(argv, input) && argv != input);
                                        require(Thread.currentThread().getContextClassLoader() == owner);
                                        calls.add(plugin);
                                        return true;
                                    });
                                } finally { thread.setContextClassLoader(before); }
                            } catch (ReflectiveOperationException error) { throw new AssertionError(error); }
                        }
                        public void publish(Object plugin) {
                            commands.publish(plugin);
                            if (plugin == failed) throw publicationFailure;
                        }
                        public void revoke(Object plugin) { commands.retire(plugin); }
                    };
                    events.clear();
                    var failedSession = host.bind(failed, owner, server, description, folder, routes);
                    try {
                        failedSession.start();
                        throw new AssertionError("downstream failure lost");
                    } catch (IllegalStateException expected) { require(expected == publicationFailure); }
                    require(commands.dispatch(op, label, input) == unknown && calls.isEmpty());
                    require(events.equals(List.of("load", "enable", "disable")));
                    events.clear();
                    var next = host.bind(replacement, owner, server, description, folder, routes);
                    next.start();
                    failedSession.stop(); // Must not retire the replacement's exact same label.
                    require(commands.dispatch(op, label, input) == handled && calls.equals(List.of(replacement)));
                    next.stop();
                    require(commands.dispatch(op, label, input) == unknown && calls.equals(List.of(replacement)));
                    require(events.equals(List.of("load", "enable", "disable")));
                }
                static void stateDrift(BukkitLifecycleHost host, Object candidate,
                                       ClassLoader owner, Server server, PluginDescriptionFile description,
                                       File folder, List<String> events, boolean duringStage)
                        throws ReflectiveOperationException {
                    var plugin = (org.bukkit.plugin.java.JavaPlugin) candidate;
                    var scope = new BukkitLifecycleHost.Scope() {
                        private void transition(boolean enable) {
                            var thread = Thread.currentThread();
                            var before = thread.getContextClassLoader();
                            thread.setContextClassLoader(owner);
                            try { plugin.setEnabled(enable); }
                            finally { thread.setContextClassLoader(before); }
                        }
                        public void stage(Object instance) {
                            events.add("stage");
                            if (duringStage) transition(true);
                        }
                        public void publish(Object instance) {
                            events.add("publish");
                            transition(false);
                        }
                        public void revoke(Object instance) { events.add("revoke"); }
                    };
                    events.clear();
                    var session = host.bind(candidate, owner, server, description, folder, scope);
                    try {
                        session.start();
                        throw new AssertionError("lifecycle accepted host-scope state drift");
                    } catch (IllegalStateException expected) {
                        require(expected.getMessage().equals(duringStage ?
                            "enabled during staging" : "disabled during publication"));
                    }
                    session.stop();
                    require(!plugin.isEnabled());
                    require(events.equals(duringStage ? List.of("stage", "enable", "revoke", "disable") :
                        List.of("stage", "load", "enable", "publish", "disable", "revoke")));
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
                        stateDrift(host, factory.newInstance(server, description, folder, events, false, false),
                            owner, server, description, folder, events, true);
                        stateDrift(host, factory.newInstance(server, description, folder, events, false, false),
                            owner, server, description, folder, events, false);
                        require(thread.getContextClassLoader() == original);
                        events.clear();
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
                        var brokenHost = new BukkitLifecycleHost(Probe.class.getClassLoader());
                        var brokenSession = brokenHost.bind(failingCleanup, owner, server, description, folder, brokenScopes);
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
                        try {
                            brokenHost.bind(replacement, owner, server, description, folder, scopes);
                            throw new AssertionError("admitted replacement after unresolved revocation");
                        } catch (IllegalStateException expected) {
                            require(expected.getMessage().contains("quarantined"));
                        }
                        require(events.isEmpty());
                        // Successful host revocation does not imply completed plugin teardown.
                        var disableHost = new BukkitLifecycleHost(Probe.class.getClassLoader());
                        var disableFailure = factory.newInstance(server, description, folder, events, false, true);
                        var disableSession = disableHost.bind(disableFailure, owner, server, description, folder, scopes);
                        disableSession.start();
                        try {
                            disableSession.stop();
                            throw new AssertionError("disable did not fail");
                        } catch (InvocationTargetException expected) {
                            require("fixed disable failure".equals(expected.getCause().getMessage()));
                        }
                        disableSession.stop();
                        require(events.equals(List.of("stage", "load", "enable", "publish", "revoke", "disable")));
                        require(thread.getContextClassLoader() == original);
                        events.clear();
                        try {
                            disableHost.bind(replacement, owner, server, description, folder, scopes);
                            throw new AssertionError("admitted replacement after incomplete disable");
                        } catch (IllegalStateException expected) {
                            require(expected.getMessage().contains("quarantined"));
                        }
                        require(events.isEmpty());
                        // A callback can return normally while leaving its plugin enabled.
                        var driftHost = new BukkitLifecycleHost(Probe.class.getClassLoader());
                        var drift = factory.newInstance(server, description, folder, events, false, false);
                        drift.getClass().getMethod("reenableOnDisable").invoke(drift);
                        var driftSession = driftHost.bind(drift, owner, server, description, folder, scopes);
                        driftSession.start();
                        try {
                            driftSession.stop();
                            throw new AssertionError("reenabled plugin was acknowledged as disabled");
                        } catch (IllegalStateException expected) {
                            require(expected.getMessage().equals("plugin remained enabled after disable"));
                        }
                        driftSession.stop();
                        require(events.equals(List.of("stage", "load", "enable", "publish", "revoke", "disable", "enable")));
                        require(thread.getContextClassLoader() == original);
                        events.clear();
                        try {
                            driftHost.bind(replacement, owner, server, description, folder, scopes);
                            throw new AssertionError("admitted replacement over a still-enabled plugin");
                        } catch (IllegalStateException expected) {
                            require(expected.getMessage().contains("quarantined"));
                        }
                        // A separate host with clean scopes still operates normally.
                        var next = host.bind(replacement, owner, server, description, folder, scopes);
                        next.start();
                        next.stop();
                        require(events.equals(List.of("stage", "load", "enable", "publish", "revoke", "disable")));
                        commandRollback(host,
                            factory.newInstance(server, description, folder, events, false, false),
                            factory.newInstance(server, description, folder, events, false, false),
                            owner, server, description, folder, events);
                        require(thread.getContextClassLoader() == original);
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
                    here / "BukkitLifecycleHost.java", here / "BukkitCommandsHost.java", *[root / s for s in source if s != "Fixture.java"]],
                   check=True, env=env, timeout=30)
    subprocess.run([jdk / "bin" / ("javac" + suffix), "-proc:none", "-cp", main,
                    "-d", plugin, root / "Fixture.java"], check=True, env=env, timeout=30)
    subprocess.run([jdk / "bin" / ("java" + suffix), "-cp", main, "Probe", plugin],
                   check=True, env=env, timeout=15)
print("PASS initialized JavaPlugin ABI subset: exact server binding, enabled flags, rollback and loader restoration.")
print("PASS owned command publication compensated after downstream failure; exact label reused and retired.")

print("PASS failed host-scope revocation quarantines lifecycle admission; separate clean host remains usable.")
print("PASS host lifecycle rejects enabled-state drift in staging or publication and retires the scope.")
print("PASS host lifecycle quarantines a plugin that remains enabled after disable.")
