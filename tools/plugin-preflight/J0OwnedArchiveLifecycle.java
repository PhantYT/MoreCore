// Repository-owned archive test, not a production plugin loader.
import java.lang.reflect.InvocationTargetException;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Files;
import java.nio.file.Path;

public final class J0OwnedArchiveLifecycle {
    private static final String MARKER = "morecore.owned.lifecycle";

    private static void require(boolean value) {
        if (!value) throw new AssertionError("unexpected owned archive lifecycle");
    }

    private static void run(Path path, boolean failEnable) throws Exception {
        require(System.getProperty(MARKER) == null);
        URL[] archive = {path.toUri().toURL()};
        try (URLClassLoader loader = new URLClassLoader(archive, ClassLoader.getPlatformClassLoader())) {
            Class<?> type = Class.forName("owned.ArchiveFixturePlugin", false, loader);
            require(type.getClassLoader() == loader && System.getProperty(MARKER) == null);
            // Inspect the exact callback signatures without initializing the class.
            var load = type.getMethod("load");
            var enable = type.getMethod("enable");
            var stop = type.getMethod("stop");
            var broken = type.getMethod("enableFail");
            var abort = type.getMethod("abortEnable");
            require(System.getProperty(MARKER) == null);
            require(load.invoke(null).equals("initialized,load"));
            require("initialized".equals(System.getProperty(MARKER)));
            if (failEnable) {
                try {
                    broken.invoke(null);
                    throw new AssertionError("expected an owned callback exception");
                } catch (InvocationTargetException failure) {
                    require(failure.getCause() instanceof IllegalStateException
                            && "fixed enable failure".equals(failure.getCause().getMessage()));
                }
                require(abort.invoke(null).equals("initialized,load,enable-failed,abort"));
            } else {
                require(enable.invoke(null).equals("initialized,load,enable"));
                require(stop.invoke(null).equals("initialized,load,enable,stop"));
            }
        } finally {
            System.clearProperty(MARKER);
        }
    }

    /** Called only with the known archive embedded at fixture build time. */
    public static int runEmbedded(byte[] archive) throws Exception {
        require(archive.length > 0 && archive.length <= 8192);
        Path directory = Files.createTempDirectory(Path.of("."), "owned-archive-");
        Path jar = directory.resolve("fixture.jar");
        try {
            Files.write(jar, archive);
            run(jar, false);
            run(jar, true);
            run(jar, false);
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
        run(Path.of(args[0]), false);
        System.out.println("Owned archive: reflection is inert; load, enable, stop run in order.");
    }
}
