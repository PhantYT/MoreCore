"""Exact command ABI and owner-scope controls on local API-shaped fixture classes."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

if len(sys.argv) not in (2, 3) or sys.argv[2:] not in ([], ["--command-dialogue"]):
    raise SystemExit("usage: test-bukkit-commands-host.py JDK [--command-dialogue]")
dialogue = sys.argv[2:] == ["--command-dialogue"]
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
        "Dialogue.java": r"""
            import org.bukkit.command.*;
            import org.bukkit.plugin.*;
            import java.nio.charset.StandardCharsets;
            import java.util.*;
            public final class Dialogue {
                static void require(boolean value) {
                    if (!value) throw new AssertionError();
                }
                static final class Sender implements CommandSender {
                    final boolean operator;
                    int permissionChecks;
                    String line;
                    Sender(boolean operator) { this.operator = operator; }
                    public boolean hasPermission(String perm) {
                        permissionChecks++;
                        return operator && perm.equals("vault.admin");
                    }
                    public void sendMessage(String text) { line = text; }
                }
                public static void main(String[] args) throws Exception {
                    // Fixed local-only harness, not a general command stream. Reject
                    // malformed, reordered, extra and overlong requests before dispatch.
                    String[] requests = {
                        "1 vault-report guest", "2 vault-info owner",
                        "3 vault-report owner", "4 vault-report retired"
                    };
                    byte[] expected = (String.join("\n", requests) + "\n").getBytes(StandardCharsets.US_ASCII);
                    byte[] actual = System.in.readNBytes(expected.length + 1);
                    require(Arrays.equals(expected, actual));
                    var host = new BukkitCommandsHost(Dialogue.class.getClassLoader());
                    Plugin plugin = new Plugin() {};
                    host.stage(plugin, List.of(
                        new BukkitCommandsHost.Declaration("vault-info", "vault.admin", true),
                        new BukkitCommandsHost.Declaration("vault-report", "vault.admin", true)));
                    var invocations = new ArrayList<String>();
                    for (String label : List.of("vault-info", "vault-report")) {
                        var command = (PluginCommand) host.forOwner(plugin, label);
                        require(command.getPlugin() == plugin);
                        command.setExecutor((source, invoked, tail) -> {
                            require(Thread.currentThread().getContextClassLoader() == plugin.getClass().getClassLoader());
                            require(invoked.equals(label) && tail.length == 0);
                            invocations.add(invoked);
                            source.sendMessage(invoked + ": owned report");
                            return true;
                        });
                    }
                    host.publish(plugin);
                    var outcomes = new ArrayList<String>();
                    for (int i = 0; i < requests.length; i++) {
                        String[] fields = requests[i].split(" ");
                        var sender = new Sender(!fields[2].equals("guest"));
                        if (fields[2].equals("retired")) host.retire(plugin);
                        var result = host.dispatch(sender, fields[1], new String[0]);
                        require(sender.permissionChecks == (i == 3 ? 0 : 1));
                        require(Objects.equals(sender.line, i == 1 || i == 2 ? fields[1] + ": owned report" : null));
                        outcomes.add("OWNED " + fields[0] + " " + result.name() + " " + fields[1]);
                    }
                    require(invocations.equals(List.of("vault-info", "vault-report")));
                    require(host.forOwner(plugin, "vault-info") == null);
                    outcomes.forEach(System.out::println);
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
                        var drift = new ClassLoader(actual) {};
                        var failure = new IllegalStateException("fixed permission callback failure");
                        for (var mode : List.of("allow", "deny", "throw")) {
                            var trace = new ArrayList<String>();
                            CommandSender sender = new CommandSender() {
                                public boolean hasPermission(String permission) {
                                    require(permission.equals("vault.admin"));
                                    require(thread.getContextClassLoader() == alternate);
                                    thread.setContextClassLoader(drift);
                                    if (mode.equals("throw")) throw failure;
                                    return mode.equals("allow");
                                }
                                public void sendMessage(String message) { trace.add(message); }
                            };
                            try {
                                var result = host.dispatch(sender, "vault-info", new String[0]);
                                require(!mode.equals("throw"));
                                require(result == (mode.equals("allow")
                                    ? BukkitCommandsHost.Result.HANDLED : BukkitCommandsHost.Result.DENIED));
                            } catch (java.lang.reflect.InvocationTargetException expected) {
                                require(mode.equals("throw") && expected.getCause() == failure);
                            }
                            require(thread.getContextClassLoader() == alternate);
                            require(trace.equals(mode.equals("allow")
                                ? List.of("vault-info: fixture report") : List.of()));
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
                   check=True, env=env, stdin=subprocess.DEVNULL, timeout=30)
    subprocess.run([jdk / "bin" / ("java" + suffix), "-cp", root, "Dialogue" if dialogue else "Probe"],
                   check=True, env=env, timeout=15)
if not dialogue:
    print("PASS Bukkit command ABI subset: staged owner, explicit exposure, permission, scoped callback and revocation.")
    print("PASS Bukkit command scope rechecked after synchronous permission-lifecycle transition; fresh request only.")
    print("PASS command permission callback restores the caller loader on allow, deny, and throw.")
