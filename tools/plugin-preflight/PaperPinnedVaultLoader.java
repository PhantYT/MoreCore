// Probe-only exact pinned Vault release loader. Never registered with MoreCore.
import io.papermc.paper.plugin.configuration.PluginMeta;
import io.papermc.paper.plugin.provider.classloader.ConfiguredPluginClassLoader;
import io.papermc.paper.plugin.provider.classloader.PluginClassLoaderGroup;
import java.io.File;
import java.util.Objects;
import java.util.logging.Logger;
import org.bukkit.Server;
import org.bukkit.plugin.PluginDescriptionFile;
import org.bukkit.plugin.java.JavaPlugin;

final class PaperPinnedVaultLoader extends ClassLoader implements ConfiguredPluginClassLoader {
    static final String OWNED_MAIN = "net.milkbowl.vault.Vault";
    private final Thread host = Thread.currentThread();
    private final Server server;
    private final PluginDescriptionFile description;
    private final File location;
    private final File data;
    private final Logger logger;
    private final java.util.Map<String, byte[]> vault = new java.util.HashMap<>();
    private JavaPlugin plugin;
    private boolean attempted;
    private boolean closed;

    PaperPinnedVaultLoader(Server server, PluginDescriptionFile description, File location, File data,
                              Logger logger) throws Exception {
        super(JavaPlugin.class.getClassLoader());
        this.server = Objects.requireNonNull(server);
        this.description = Objects.requireNonNull(description);
        if (!OWNED_MAIN.equals(description.getMain()) || !location.isAbsolute() || !data.isAbsolute()
                )
            throw new IllegalArgumentException("Only a bounded owned bootstrap fixture is admitted");
        this.location = location;
        this.data = data;
        this.logger = Objects.requireNonNull(logger);
        byte[] raw;
        try (var in = java.nio.file.Files.newInputStream(location.toPath())) { raw = in.readNBytes(272260); }
        if (raw.length != 272259 || !java.util.HexFormat.of().formatHex(
                java.security.MessageDigest.getInstance("SHA-256").digest(raw)).equals(
                "a6b5ed97f43a5cf5bbaf00a7c8cd23c5afc9bd003f849875af8b36e6cf77d01d"))
            throw new IllegalArgumentException("Unpinned archive");
        try (var zip = new java.util.zip.ZipInputStream(new java.io.ByteArrayInputStream(raw))) {
            for (var entry = zip.getNextEntry(); entry != null; entry = zip.getNextEntry()) {
                var name = entry.getName();
                if (name.startsWith("net/milkbowl/vault/") && name.endsWith(".class")) {
                    var bytes = zip.readNBytes(32769);
                    if (bytes.length > 32768 || vault.size() >= 160 || vault.putIfAbsent(name, bytes) != null)
                        throw new IllegalArgumentException("Unexpected bounded class inventory");
                }
            }
        }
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
        if (name.startsWith("net.milkbowl.vault.")) {
            Class<?> type = findLoadedClass(name);
            if (type == null) {
                var bytes = vault.get(name.replace('.', '/') + ".class");
                if (bytes == null) throw new ClassNotFoundException(name);
                type = defineClass(name, bytes, 0, bytes.length);
            }
            if (resolve) resolveClass(type);
            return type;
        }
        // Do not fall back to another plugin loader or ambient application classes.
        if (!name.startsWith("java.") && !name.startsWith("org.bukkit.")
                && !name.startsWith("io.papermc.paper.") && !name.startsWith("net.kyori.") && !name.startsWith("javax.") && !name.startsWith("com.google.gson."))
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

    @Override public java.net.URL getResource(String name) { return null; }
    @Override public java.io.InputStream getResourceAsStream(String name) { return null; }

    @Override public void close() {
        checkOwner();
        closed = true;
        vault.clear();
        plugin = null;
    }
}
