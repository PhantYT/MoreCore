// Two fixed repository-owned archives. Do not run with an external plugin.
import java.lang.reflect.InvocationTargetException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;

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

        @Override public void close() throws java.io.IOException {
            loader.close();
            require(loader.getResource(RESOURCE) == null);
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
        try (var provider = new Archive("Provider", "provider-owned.jar");
             var consumer = new Archive("Consumer", "consumer-owned.jar")) {
            for (var step : EXPECTED_PLAN) {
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
                    } catch (InvocationTargetException error) {
                        require(archive == consumer ? failStartup && enabled.isEmpty()
                            : failPostworld && enabled.equals(java.util.Set.of("Consumer")));
                        var primary = error.getCause();
                        require(primary instanceof IllegalStateException
                            && primary.getMessage().equals("owned " + phase + " failure"));
                        require(thread.getContextClassLoader() == host);
                        trace.add(step + ":failed");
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
                provider.callback("disable", false);
                consumer.callback("disable", false);
                trace.add("disable:Provider");
                trace.add("disable:Consumer");
            } else {
                require(enabled.isEmpty());
            }
        }
        require(thread.getContextClassLoader() == host);
        trace.add("archives-closed");
        trace.forEach(System.out::println);
    }
}
