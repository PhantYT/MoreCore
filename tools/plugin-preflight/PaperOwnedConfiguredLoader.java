// Probe-only trusted loader for one locally compiled MoreCore fixture. Never point it at installed plugins.
import io.papermc.paper.plugin.configuration.PluginMeta;
import io.papermc.paper.plugin.provider.classloader.ConfiguredPluginClassLoader;
import io.papermc.paper.plugin.provider.classloader.PluginClassLoaderGroup;
import java.io.File;
import java.util.Objects;
import java.util.logging.Logger;
import org.bukkit.Server;
import org.bukkit.plugin.PluginDescriptionFile;
import org.bukkit.plugin.java.JavaPlugin;

final class PaperOwnedConfiguredLoader extends ClassLoader implements ConfiguredPluginClassLoader {
    static final String OWNED_MAIN = "morecore.paperfixture.BootstrapWitness";
    private final Thread host = Thread.currentThread();
    private final Server server;
    private final PluginDescriptionFile description;
    private final File location;
    private final File data;
    private final Logger logger;
    private byte[] ownedBytes;
    private JavaPlugin plugin;
    private boolean attempted;
    private boolean closed;

    PaperOwnedConfiguredLoader(Server server, PluginDescriptionFile description, File location, File data,
                              Logger logger, byte[] ownedBytes) {
        super(JavaPlugin.class.getClassLoader());
        this.server = Objects.requireNonNull(server);
        this.description = Objects.requireNonNull(description);
        if (!OWNED_MAIN.equals(description.getMain()) || !location.isAbsolute() || !data.isAbsolute()
                || ownedBytes.length < 8 || ownedBytes.length > 8192)
            throw new IllegalArgumentException("Only a bounded owned bootstrap fixture is admitted");
        this.location = location;
        this.data = data;
        this.logger = Objects.requireNonNull(logger);
        this.ownedBytes = ownedBytes.clone();
    }

    private void checkOwner() {
        if (closed || Thread.currentThread() != host)
            throw new IllegalStateException("Closed or foreign Paper fixture loader");
    }

    @Override public PluginMeta getConfiguration() { return description; }
    @Override public JavaPlugin getPlugin() { return plugin; }
    @Override public PluginClassLoaderGroup getGroup() { return null; }

    @Override public Class<?> loadClass(String name, boolean resolve, boolean checkGlobal, boolean checkLibraries)
            throws ClassNotFoundException {
        if (checkGlobal || checkLibraries)
            throw new ClassNotFoundException("Paper fixture has no global group or plugin libraries");
        return loadClass(name, resolve);
    }

    @Override protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
        checkOwner();
        if (OWNED_MAIN.equals(name)) {
            Class<?> type = findLoadedClass(name);
            if (type == null) type = defineClass(name, ownedBytes, 0, ownedBytes.length);
            if (resolve) resolveClass(type);
            return type;
        }
        // Do not fall back to another plugin loader or ambient application classes.
        if (!name.startsWith("java.") && !name.startsWith("org.bukkit.")
                && !name.startsWith("io.papermc.paper."))
            throw new ClassNotFoundException(name);
        return super.loadClass(name, resolve);
    }

    @Override public void init(JavaPlugin instance) {
        checkOwner();
        if (attempted || instance.getClass().getClassLoader() != this
                || !instance.getClass().getName().equals(OWNED_MAIN)
                || Thread.currentThread().getContextClassLoader() != this)
            throw new IllegalStateException("Unadmitted paper fixture constructor");
        attempted = true;
        instance.init(server, description, data, location, this, description, logger);
        plugin = instance;
    }

    @Override public void close() {
        checkOwner();
        closed = true;
        ownedBytes = null;
        plugin = null;
    }
}
