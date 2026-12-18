// Two fixed repository-owned archives. Do not run with an external plugin.
import java.lang.reflect.InvocationTargetException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.LinkedHashMap;
import java.util.Map;

public final class J0OwnedPaperPhaseArchives {
    private static final String RESOURCE = "owned/phase.txt";
    private static final List<String> EXPECTED_PLAN = List.of(
        "construct:Provider", "construct:Consumer", "load:Provider", "load:Consumer",
        "startup:Consumer", "postworld:Provider");

    @FunctionalInterface
    private interface Call { Object run() throws ReflectiveOperationException; }

    private static Object scoped(URLClassLoader owner, Call call) throws ReflectiveOperationException {
        var thread = Thread.currentThread();
        var previous = thread.getContextClassLoader();
        thread.setContextClassLoader(owner);
        try {
            return call.run();
        } finally {
            thread.setContextClassLoader(previous);
        }
    }

    private static final class Archive implements AutoCloseable {
        final String name;
        final URLClassLoader loader;
        Class<?> entry;
        Object fixture;

        Archive(String name, String file) throws Exception {
            this.name = name;
            loader = new URLClassLoader(new URL[] {Path.of(file).toUri().toURL()},
                ClassLoader.getPlatformClassLoader());
        }

        void construct() throws ReflectiveOperationException {
            entry = Class.forName("owned.PhasePlugin", false, loader);
            require(entry.getClassLoader() == loader);
            var service = entry.getMethod("contextService");
            require(service.invoke(null).equals("unavailable"));
            require(scoped(loader, () -> service.invoke(null)).equals(name));
            fixture = scoped(loader, () -> entry.getConstructor().newInstance());
        }

        void callback(String method, boolean fail) throws ReflectiveOperationException {
            var result = scoped(loader, () -> entry.getMethod(method, boolean.class).invoke(fixture, fail));
            require(result.equals(name + ":" + method));
        }

        String statusCommand(String sender, String argument) throws ReflectiveOperationException {
            return (String) scoped(loader, () -> entry.getMethod("statusCommand", String.class, String.class)
                .invoke(fixture, sender, argument));
        }

        @Override public void close() throws java.io.IOException {
            loader.close();
            require(loader.getResource(RESOURCE) == null);
        }
    }

    // A nested dependency callback may switch loaders but must leave the
    // outer callback's context intact, including on an inner callback failure.
    private static void verifyNestedArchiveScope(Archive outer, Archive inner)
            throws ReflectiveOperationException {
        var thread = Thread.currentThread();
        var host = thread.getContextClassLoader();
        scoped(outer.loader, () -> {
            var service = outer.entry.getMethod("contextService");
            require(service.invoke(null).equals(outer.name));
            require(inner.statusCommand("operator", "summary").equals(inner.name + ":status:operator:summary"));
            require(thread.getContextClassLoader() == outer.loader && service.invoke(null).equals(outer.name));
            try {
                inner.statusCommand("operator", "fail");
                throw new AssertionError("nested callback did not fail");
            } catch (InvocationTargetException error) {
                require(error.getCause() instanceof IllegalStateException
                    && "owned command failed".equals(error.getCause().getMessage()));
                require(thread.getContextClassLoader() == outer.loader && service.invoke(null).equals(outer.name));
            }
            return null;
        });
        require(thread.getContextClassLoader() == host);
    }

    // The host publishes the fixed, scoped command set only after both enable phases succeed.
    // The map stays private so admission cannot escape to an older or partially enabled archive.
    private enum Sender {
        CONSOLE("console"), OPERATOR("operator"), PLAYER("player");

        final String displayName;
        Sender(String displayName) { this.displayName = displayName; }
    }

    private static final class HostCommands {
        private final Map<String, Archive> pending = new LinkedHashMap<>();
        private Map<String, Archive> active = Map.of();

        void stage(Archive archive) {
            var name = archive.name.equals("Provider") ? "provider:status" : "consumer:status";
            require(active.isEmpty() && pending.putIfAbsent(name, archive) == null);
        }

        void publish() {
            require(active.isEmpty() && pending.size() == 2);
            active = Map.copyOf(pending);
            pending.clear();
        }

        void revoke() {
            active = Map.of();
            pending.clear();
        }

        String dispatch(Sender sender, String name, List<String> arguments) throws ReflectiveOperationException {
            var owner = active.get(name);
            if (owner == null) return "unavailable";
            // Permission and usage checks happen before the archive callback.
            if (sender == Sender.PLAYER) return "denied";
            if (arguments.size() != 1 || !List.of("summary", "detail", "fail").contains(arguments.getFirst()))
                return "usage";
            try {
                return owner.statusCommand(sender.displayName, arguments.getFirst());
            } catch (InvocationTargetException error) {
                if (error.getCause() instanceof IllegalStateException cause
                        && "owned command failed".equals(cause.getMessage())) return "command-failed";
                throw error;
            }
        }

        void requireHidden() throws ReflectiveOperationException {
            require(dispatch(Sender.CONSOLE, "provider:status", List.of("summary")).equals("unavailable")
                && dispatch(Sender.CONSOLE, "consumer:status", List.of("summary")).equals("unavailable"));
        }
    }

    private static void require(boolean valid) {
        if (!valid) throw new AssertionError("owned archive phase invariant");
    }

    public static void main(String[] args) throws Exception {
        if (args.length != EXPECTED_PLAN.size() + 1
                || !List.of("success", "consumer-fails", "provider-fails",
                            "provider-abort-fails", "both-cleanups-fail").contains(args[0])
                || !List.of(args).subList(1, args.length).equals(EXPECTED_PLAN)) {
            System.err.println("Owned archive phase plan refused before opening either archive.");
            System.exit(2);
        }
        boolean failStartup = args[0].equals("consumer-fails");
        boolean failDisable = args[0].equals("both-cleanups-fail");
        boolean failAbort = args[0].equals("provider-abort-fails") || failDisable;
        boolean failPostworld = args[0].equals("provider-fails") || failAbort;
        var thread = Thread.currentThread();
        var host = thread.getContextClassLoader();
        var trace = new ArrayList<String>();
        var loaded = new HashSet<String>();
        var enabled = new HashSet<String>();
        var commands = new HostCommands();
        try (var provider = new Archive("Provider", "provider-owned.jar");
             var consumer = new Archive("Consumer", "consumer-owned.jar")) {
            for (var step : EXPECTED_PLAN) {
                commands.requireHidden();
                var parts = step.split(":", 2);
                var phase = parts[0];
                var archive = parts[1].equals("Provider") ? provider : consumer;
                if (phase.equals("construct")) {
                    archive.construct();
                } else if (phase.equals("load")) {
                    require(provider.fixture != null && consumer.fixture != null);
                    require(provider.entry != consumer.entry);
                    var other = archive == provider ? consumer : provider;
                    // Identical binary names in another plugin's private loader do
                    // not satisfy this plugin's service interface identity.
                    try {
                        scoped(other.loader, () -> archive.entry.getMethod("contextService").invoke(null));
                        throw new AssertionError("foreign service was accepted");
                    } catch (InvocationTargetException error) {
                        require(error.getCause() instanceof java.util.ServiceConfigurationError);
                    }
                    require(thread.getContextClassLoader() == host);
                    archive.callback("load", false);
                    require(loaded.add(archive.name));
                } else {
                    require(loaded.size() == 2);
                    if (archive == consumer) require(enabled.isEmpty());
                    if (archive == provider) require(enabled.contains("Consumer"));
                    try {
                        archive.callback("enable", archive == consumer ? failStartup : failPostworld);
                        require(enabled.add(archive.name));
                        commands.stage(archive);
                    } catch (InvocationTargetException error) {
                        require(archive == consumer ? failStartup && enabled.isEmpty()
                            : failPostworld && enabled.equals(java.util.Set.of("Consumer")));
                        var primary = error.getCause();
                        require(primary instanceof IllegalStateException
                            && primary.getMessage().equals("owned " + phase + " failure"));
                        require(thread.getContextClassLoader() == host);
                        trace.add(step + ":failed");
                        commands.revoke();
                        commands.requireHidden();
                        trace.add("commands-withheld");
                        try {
                            archive.callback("abort", failAbort);
                            trace.add("abort:" + archive.name);
                        } catch (InvocationTargetException cleanup) {
                            require(failAbort && archive == provider
                                && cleanup.getCause() instanceof IllegalStateException
                                && cleanup.getCause().getMessage().equals("owned abort failure"));
                            primary.addSuppressed(cleanup.getCause());
                            trace.add("abort:" + archive.name + ":failed");
                        }
                        require(thread.getContextClassLoader() == host);
                        if (archive == provider) {
                            try {
                                consumer.callback("disable", failDisable);
                                require(!failDisable);
                                trace.add("disable:Consumer");
                            } catch (InvocationTargetException cleanup) {
                                require(failDisable && cleanup.getCause() instanceof IllegalStateException
                                    && cleanup.getCause().getMessage().equals("owned disable failure"));
                                primary.addSuppressed(cleanup.getCause());
                                trace.add("disable:Consumer:failed");
                            } finally {
                                require(enabled.remove("Consumer"));
                            }
                        }
                        require(thread.getContextClassLoader() == host);
                        var failures = primary.getSuppressed();
                        require(primary.getMessage().equals("owned " + phase + " failure")
                            && failures.length == (failDisable ? 2 : failAbort ? 1 : 0));
                        if (failAbort) require(failures[0].getMessage().equals("owned abort failure"));
                        if (failDisable) require(failures[1].getMessage().equals("owned disable failure"));
                        break;
                    }
                }
                require(thread.getContextClassLoader() == host);
                trace.add(step);
            }
            if (!failStartup && !failPostworld) {
                require(enabled.size() == 2);
                commands.requireHidden();
                commands.publish();
                require(commands.dispatch(Sender.OPERATOR, "status", List.of("summary")).equals("unavailable"));
                require(commands.dispatch(Sender.PLAYER, "consumer:status", List.of("detail")).equals("denied"));
                require(commands.dispatch(Sender.CONSOLE, "consumer:status", List.of()).equals("usage"));
                require(commands.dispatch(Sender.OPERATOR, "consumer:status", List.of("other")).equals("usage"));
                require(commands.dispatch(Sender.OPERATOR, "consumer:status", List.of("fail"))
                    .equals("command-failed"));
                require(thread.getContextClassLoader() == host);
                require(commands.dispatch(Sender.CONSOLE, "provider:status", List.of("summary"))
                    .equals("Provider:status:console:summary"));
                require(commands.dispatch(Sender.OPERATOR, "consumer:status", List.of("detail"))
                    .equals("Consumer:status:operator:detail"));
                require(thread.getContextClassLoader() == host);
                trace.add("commands-dispatched");
                verifyNestedArchiveScope(provider, consumer);
                verifyNestedArchiveScope(consumer, provider);
                trace.add("nested-archive-scope-restored");
                trace.add("command-denial-usage-and-failure-contained");
                commands.revoke();
                commands.requireHidden();
                trace.add("commands-revoked");
                provider.callback("disable", false);
                consumer.callback("disable", false);
                trace.add("disable:Provider");
                trace.add("disable:Consumer");
            } else {
                require(enabled.isEmpty());
            }
        }
        require(thread.getContextClassLoader() == host);
        commands.requireHidden();
        trace.add("archives-closed");
        trace.forEach(System.out::println);
    }
}
