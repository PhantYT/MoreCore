// Repository-owned archive test, not a production plugin loader.
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Files;
import java.nio.file.Path;

public final class J0OwnedArchiveLifecycle {
    private static final String MARKER = "morecore.owned.lifecycle";

    private static void require(boolean value) {
        if (!value) throw new AssertionError("unexpected owned archive lifecycle");
    }

    private static Object invokeScoped(Method method, ClassLoader owner) throws Exception {
        var thread = Thread.currentThread();
        var previous = thread.getContextClassLoader();
        thread.setContextClassLoader(owner);
        try {
            return method.invoke(null);
        } finally {
            thread.setContextClassLoader(previous);
        }
    }

    private static void run(Path path, boolean failEnable, boolean checkResource) throws Exception {
        require(System.getProperty(MARKER) == null);
        URL[] archive = {path.toUri().toURL()};
        ClassLoader host = Thread.currentThread().getContextClassLoader();
        String resource = "owned/lifecycle-context.fixture";
        URLClassLoader loader = new URLClassLoader(archive, ClassLoader.getPlatformClassLoader());
        try (loader) {
            require(!checkResource || host == null || host.getResource(resource) == null);
            Class<?> type = Class.forName("owned.ArchiveFixturePlugin", false, loader);
            require(type.getClassLoader() == loader && System.getProperty(MARKER) == null);
            // Inspect the exact callback signatures without initializing the class.
            var load = type.getMethod("load");
            var enable = type.getMethod("enable");
            var stop = type.getMethod("stop");
            var broken = type.getMethod("enableFail");
            var abort = type.getMethod("abortEnable");
            require(System.getProperty(MARKER) == null);
            require(invokeScoped(load, loader).equals("initialized,load"));
            require(Thread.currentThread().getContextClassLoader() == host);
            if (checkResource) {
                require(invokeScoped(type.getMethod("privateResource"), loader).equals("archive-only"));
                require(Thread.currentThread().getContextClassLoader() == host);
            }
            require("initialized".equals(System.getProperty(MARKER)));
            if (failEnable) {
                try {
                    invokeScoped(broken, loader);
                    throw new AssertionError("expected an owned callback exception");
                } catch (InvocationTargetException failure) {
                    require(Thread.currentThread().getContextClassLoader() == host);
                    require(failure.getCause() instanceof IllegalStateException
                            && "fixed enable failure".equals(failure.getCause().getMessage()));
                }
                require(invokeScoped(abort, loader).equals("initialized,load,enable-failed,abort"));
            } else {
                require(invokeScoped(enable, loader).equals("initialized,load,enable"));
                require(invokeScoped(stop, loader).equals("initialized,load,enable,stop"));
            }
        } finally {
            System.clearProperty(MARKER);
        }
        require(Thread.currentThread().getContextClassLoader() == host);
        require(!checkResource || loader.getResource(resource) == null);
    }

    /** Called only with the known archive embedded at fixture build time. */
    public static int runEmbedded(byte[] archive) throws Exception {
        require(archive.length > 0 && archive.length <= 8192);
        Path directory = Files.createTempDirectory(Path.of("."), "owned-archive-");
        Path jar = directory.resolve("fixture.jar");
        try {
            Files.write(jar, archive);
            run(jar, false, true);
            run(jar, true, true);
            run(jar, false, true);
        } finally {
            try {
                Files.deleteIfExists(jar);
            } finally {
                Files.delete(directory);
            }
        }
        require(System.getProperty(MARKER) == null && Files.notExists(directory));
        return 3;
    }

    public static void main(String[] args) throws Exception {
        require(args.length == 1);
        run(Path.of(args[0]), false, false);
        System.out.println("Owned archive: reflection is inert; load, enable, stop run in order.");
    }
}
