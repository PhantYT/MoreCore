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
                || !List.of("success", "consumer-fails").contains(args[0])
                || !List.of(args).subList(1, args.length).equals(EXPECTED_PLAN)) {
            System.err.println("Owned archive phase plan refused before opening either archive.");
            System.exit(2);
        }
        boolean fail = args[0].equals("consumer-fails");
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
                    archive.callback("load", false);
                    require(loaded.add(archive.name));
                } else {
                    require(loaded.size() == 2);
                    if (archive == consumer) require(enabled.isEmpty());
                    if (archive == provider) require(enabled.contains("Consumer"));
                    try {
                        archive.callback("enable", archive == consumer && fail);
                        require(enabled.add(archive.name));
                    } catch (InvocationTargetException error) {
                        require(fail && archive == consumer && enabled.isEmpty());
                        require(error.getCause() instanceof IllegalStateException
                            && error.getCause().getMessage().equals("owned startup failure"));
                        require(thread.getContextClassLoader() == host);
                        trace.add("startup:Consumer:failed");
                        consumer.callback("abort", false);
                        trace.add("abort:Consumer");
                        break;
                    }
                }
                require(thread.getContextClassLoader() == host);
                trace.add(step);
            }
            if (!fail) {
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
