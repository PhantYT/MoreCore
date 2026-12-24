"""Exact command ABI and owner-scope controls on local API-shaped fixture classes."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

jdk = Path(sys.argv[1]).resolve(strict=True)
suffix = ".exe" if os.name == "nt" else ""
here = Path(__file__).resolve().parent
env = {key: os.environ[key] for key in ("SystemRoot",) if key in os.environ}
with tempfile.TemporaryDirectory(prefix="morecore-bukkit-commands-") as directory:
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
        "Probe.java": """
            import org.bukkit.command.*;
            import org.bukkit.plugin.*;
            import java.util.*;
            public final class Probe {
                static void require(boolean value) {
                    if (!value) throw new AssertionError();
                }
                static final class Sender implements CommandSender {
                    final boolean operator;
                    String line;
                    Sender(boolean operator) { this.operator = operator; }
                    public boolean hasPermission(String perm) { return operator && perm.equals("vault.admin"); }
                    public void sendMessage(String text) { line = text; }
                }
                public static void main(String[] args) throws Exception {
                    var thread = Thread.currentThread();
                    var actual = thread.getContextClassLoader();
                    var host = new BukkitCommandsHost(Probe.class.getClassLoader());
                    Plugin a = new Plugin() {}, b = new Plugin() {};
                    var op = new Sender(true);
                    var guest = new Sender(false);
                    var none = BukkitCommandsHost.Result.UNKNOWN;
                    host.stage(a, List.of(
                        new BukkitCommandsHost.Declaration("vault-info", "vault.admin", true),
                        new BukkitCommandsHost.Declaration("vault-convert", "vault.admin", false)));
                    require(host.dispatch(op, "vault-info", new String[0]) == none);
                    require(host.forOwner(b, "vault-info") == null);
                    var cmd = (PluginCommand) host.forOwner(a, "vault-info");
                    require(cmd.getPlugin() == a);
                    cmd.setExecutor((source, label, tail) -> {
                        require(thread.getContextClassLoader() == a.getClass().getClassLoader());
                        if (tail.length == 0) source.sendMessage(label + ": fixture report");
                        else throw new IllegalStateException("fixed callback failure");
                        return true;
                    });
                    host.publish(a);
                    require(host.dispatch(op, "vault-convert", new String[0]) == none);
                    require(host.dispatch(guest, "vault-info", new String[0]) == BukkitCommandsHost.Result.DENIED);
                    require(guest.line == null);
                    var foreignThreadRejected = new java.util.concurrent.atomic.AtomicBoolean();
                    var foreign = new Thread(() -> {
                        try { host.dispatch(op, "vault-info", new String[0]); }
                        catch (IllegalStateException expected) { foreignThreadRejected.set(true); }
                        catch (ReflectiveOperationException error) { throw new AssertionError(error); }
                    });
                    foreign.start();
                    foreign.join();
                    require(foreignThreadRejected.get());
                    require(op.line == null);
                    try {
                        host.stage(b, List.of(
                            new BukkitCommandsHost.Declaration("other", "vault.admin", true),
                            new BukkitCommandsHost.Declaration("vault-info", "vault.admin", true)));
                        throw new AssertionError();
                    } catch (IllegalArgumentException expected) {}
                    require(host.forOwner(b, "other") == null);
                    var alternate = new ClassLoader(actual) {};
                    thread.setContextClassLoader(alternate);
                    try {
                        require(host.forOwner(a, "vault-info") == null);
                        require(host.dispatch(op, "vault-info", new String[0]) == BukkitCommandsHost.Result.HANDLED);
                        require(op.line.equals("vault-info: fixture report"));
                        require(thread.getContextClassLoader() == alternate);
                        try {
                            host.dispatch(op, "vault-info", new String[] {"fail"});
                            throw new AssertionError();
                        } catch (java.lang.reflect.InvocationTargetException expected) {
                            require(expected.getCause() instanceof IllegalStateException);
                            require(thread.getContextClassLoader() == alternate);
                        }
                    } finally { thread.setContextClassLoader(actual); }
                    host.retire(a);
                    require(host.dispatch(op, "vault-info", new String[0]) == none);
                    require(host.forOwner(a, "vault-info") == null);

                    // A host-owned permission provider may trigger a synchronous
                    // lifecycle transition. A request captured before that
                    // transition cannot be retargeted to a fresh registration.
                    final var declared = List.of(new BukkitCommandsHost.Declaration(
                        "lifecycle-info", "vault.admin", true));
                    host.stage(a, declared);
                    var oldCommand = (PluginCommand) host.forOwner(a, "lifecycle-info");
                    var callbacks = new ArrayList<String>();
                    oldCommand.setExecutor((source, label, tail) -> {
                        callbacks.add("old");
                        return true;
                    });
                    host.publish(a);
                    CommandSender retiring = new CommandSender() {
                        public boolean hasPermission(String permission) {
                            require(permission.equals("vault.admin"));
                            host.retire(a);
                            try {
                                host.stage(a, declared); // Same owner object and label; new registration.
                                var replacement = (PluginCommand) host.forOwner(a, "lifecycle-info");
                                require(replacement != oldCommand);
                                replacement.setExecutor((source, label, tail) -> {
                                    callbacks.add("replacement");
                                    return true;
                                });
                                host.publish(a);
                            } catch (ReflectiveOperationException error) {
                                throw new AssertionError(error);
                            }
                            return true;
                        }
                        public void sendMessage(String message) { throw new AssertionError(message); }
                    };
                    require(host.dispatch(retiring, "lifecycle-info", new String[0]) == none);
                    require(callbacks.isEmpty());
                    require(thread.getContextClassLoader() == actual);
                    require(host.dispatch(op, "lifecycle-info", new String[0]) == BukkitCommandsHost.Result.HANDLED);
                    require(callbacks.equals(List.of("replacement")));
                    host.retire(a);
                    require(host.dispatch(op, "lifecycle-info", new String[0]) == none);
                }
            }
        """,
    }
    for path, body in source.items():
        dest = root / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(body, encoding="utf-8")
    subprocess.run([jdk / "bin" / ("javac" + suffix), "-proc:none", "-d", root,
                    here / "BukkitCommandsHost.java", *[root / s for s in source]],
                   check=True, env=env, timeout=30)
    subprocess.run([jdk / "bin" / ("java" + suffix), "-cp", root, "Probe"],
                   check=True, env=env, timeout=15)
print("PASS Bukkit command ABI subset: staged owner, explicit exposure, permission, scoped callback and revocation.")
print("PASS Bukkit command scope rechecked after synchronous permission-lifecycle transition; fresh request only.")
