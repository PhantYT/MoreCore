// Repository-owned archive test, not a production plugin loader.
import java.io.IOException;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.jar.Attributes;
import java.util.jar.JarFile;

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

    private static void requireOnlyOwnedArchive(Path path) throws IOException {
        long size = Files.size(path);
        if (size == 0 || size > 8192) throw new IOException("invalid owned archive size");
        try (var jar = new JarFile(path.toFile(), false)) {
            if (jar.size() > 64) throw new IOException("too many entries in owned archive");
            int manifests = 0;
            var entries = jar.entries();
            while (entries.hasMoreElements()) {
                var entry = entries.nextElement();
                var name = entry.getName();
                if (name.equalsIgnoreCase(JarFile.MANIFEST_NAME)) {
                    if (++manifests > 1) throw new IOException("duplicate owned archive manifest");
                    if (entry.isDirectory() || entry.getSize() < 0 || entry.getSize() > 4096)
                        throw new IOException("invalid owned archive manifest size");
                }
                if (name.equalsIgnoreCase("META-INF/INDEX.LIST"))
                    throw new IOException("owned archive cannot declare an index");
            }
            var manifest = jar.getManifest();
            if (manifest != null && manifest.getMainAttributes().containsKey(Attributes.Name.CLASS_PATH))
                throw new IOException("owned archive cannot declare Class-Path");
        }
    }

    private static void run(Path path, boolean failLoad, boolean failEnable, boolean checkResource) throws Exception {
        require(System.getProperty(MARKER) == null);
        requireOnlyOwnedArchive(path);
        URL[] archive = {path.toUri().toURL()};
        ClassLoader host = Thread.currentThread().getContextClassLoader();
        String resource = "owned/lifecycle-context.fixture";
        String unopened = "owned.DeferredArchiveFixture";
        String unopenedBytes = "owned/DeferredArchiveFixture.class";
        Class<?> type;
        URLClassLoader loader = new URLClassLoader(archive, ClassLoader.getPlatformClassLoader());
        try (loader) {
            require(!checkResource || host == null || host.getResource(resource) == null);
            type = Class.forName("owned.ArchiveFixturePlugin", false, loader);
            require(loader.findResource(unopenedBytes) != null);
            require(type.getClassLoader() == loader && System.getProperty(MARKER) == null);
            // Inspect the exact callback signatures without initializing the class.
            var load = type.getMethod("load");
            var enable = type.getMethod("enable");
            var stop = type.getMethod("stop");
            var broken = type.getMethod("enableFail");
            var abort = type.getMethod("abortEnable");
            var brokenLoad = type.getMethod("loadFail");
            var observedTrace = type.getMethod("observedTrace");
            require(System.getProperty(MARKER) == null);
            if (failLoad) {
                try {
                    invokeScoped(brokenLoad, loader);
                    throw new AssertionError("expected an owned load exception");
                } catch (InvocationTargetException failure) {
                    require(failure.getCause() instanceof IllegalStateException
                        && "fixed load failure".equals(failure.getCause().getMessage()));
                }
                require(Thread.currentThread().getContextClassLoader() == host);
                require(invokeScoped(observedTrace, loader).equals("initialized,load-failed"));
            } else {
                require(invokeScoped(load, loader).equals("initialized,load"));
            }
            require(Thread.currentThread().getContextClassLoader() == host);
            if (checkResource) {
                require(invokeScoped(type.getMethod("privateResource"), loader).equals("archive-only"));
                require(Thread.currentThread().getContextClassLoader() == host);
            }
            require("initialized".equals(System.getProperty(MARKER)));
            if (failLoad) {
                require(invokeScoped(observedTrace, loader).equals("initialized,load-failed"));
            } else if (failEnable) {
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
        require(loader.findResource(unopenedBytes) == null);
        // Closing blocks new archive definitions; it does not unload or
        // invalidate classes that this loader had already defined.
        require(Class.forName(type.getName(), false, loader) == type);
        try {
            Class.forName(unopened, false, loader);
            throw new AssertionError("closed loader defined a previously unresolved owned class");
        } catch (ClassNotFoundException expected) {
            require(System.getProperty(MARKER) == null);
        }
    }

    /** Called only with the known archive embedded at fixture build time. */
    public static int runEmbedded(byte[] archive) throws Exception {
        require(archive.length > 0 && archive.length <= 8192);
        Path directory = Files.createTempDirectory(Path.of("."), "owned-archive-");
        Path jar = directory.resolve("fixture.jar");
        try {
            Files.write(jar, archive);
            run(jar, false, false, true);
            run(jar, true, false, true);
            run(jar, false, true, true);
            run(jar, false, false, true);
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
        run(Path.of(args[0]), false, false, false);
        run(Path.of(args[0]), true, false, false);
        run(Path.of(args[0]), false, false, false);
        System.out.println("Owned archive: reflection is inert; load, enable, stop run in order.");
        System.out.println("Owned archive close: existing class identity retained, new class definition refused.");
        System.out.println("Owned archive load failure: no enable or stop, loader closed, fresh instance succeeds.");
    }
}
