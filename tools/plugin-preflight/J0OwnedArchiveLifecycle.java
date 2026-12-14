// Repository-owned archive test, not a production plugin loader.
import java.net.URL;
import java.net.URLClassLoader;
import java.nio.file.Path;

public final class J0OwnedArchiveLifecycle {
    private static void require(boolean value) {
        if (!value) throw new AssertionError("unexpected owned archive lifecycle");
    }

    public static void main(String[] args) throws Exception {
        require(args.length == 1 && System.getProperty("morecore.owned.lifecycle") == null);
        URL[] archive = {Path.of(args[0]).toUri().toURL()};
        try (URLClassLoader loader = new URLClassLoader(archive, ClassLoader.getPlatformClassLoader())) {
            Class<?> type = Class.forName("owned.ArchiveFixturePlugin", false, loader);
            require(type.getClassLoader() == loader);
            require(System.getProperty("morecore.owned.lifecycle") == null);
            // Inspect the exact callback signatures without initializing the class.
            var load = type.getMethod("load");
            var enable = type.getMethod("enable");
            var stop = type.getMethod("stop");
            require(System.getProperty("morecore.owned.lifecycle") == null);
            require(load.invoke(null).equals("initialized,load"));
            require(enable.invoke(null).equals("initialized,load,enable"));
            require(stop.invoke(null).equals("initialized,load,enable,stop"));
        }
        System.out.println("Owned archive: reflection is inert; load, enable, stop run in order.");
    }
}
