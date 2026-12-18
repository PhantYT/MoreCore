import java.io.File;
import java.lang.reflect.Proxy;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.logging.Logger;
import org.bukkit.command.CommandSender;
import org.bukkit.command.PluginCommand;
import org.bukkit.plugin.ServicesManager;
import org.bukkit.Bukkit;
import org.bukkit.Server;
import org.bukkit.plugin.PluginDescriptionFile;
import org.bukkit.plugin.java.JavaPlugin;

@SuppressWarnings({"deprecation", "removal"})
public final class PaperPinnedVaultProbe {
    public static final class BuildInfo implements io.papermc.paper.ServerBuildInfo {
        public net.kyori.adventure.key.Key brandId() {
            return net.kyori.adventure.key.Key.key("morecore", "owned-probe");
        }
        public boolean isBrandCompatible(net.kyori.adventure.key.Key value) { return brandId().equals(value); }
        public String brandName() { return "MoreCore local API probe"; }
        public String minecraftVersionId() { return "1.21.11"; }
        public String minecraftVersionName() { return minecraftVersionId(); }
        public java.util.OptionalInt buildNumber() { return java.util.OptionalInt.empty(); }
        public java.time.Instant buildTime() { return java.time.Instant.EPOCH; }
        public java.util.Optional<String> gitBranch() { return java.util.Optional.empty(); }
        public java.util.Optional<String> gitCommit() { return java.util.Optional.empty(); }
        public String asString(StringRepresentation mode) { return brandName(); }
    }

    public static final class InertPluginLoader implements org.bukkit.plugin.PluginLoader {
        public org.bukkit.plugin.Plugin loadPlugin(File file) { throw denied(); }
        public PluginDescriptionFile getPluginDescription(File file) { throw denied(); }
        public java.util.regex.Pattern[] getPluginFileFilters() { return new java.util.regex.Pattern[0]; }
        public java.util.Map<Class<? extends org.bukkit.event.Event>, java.util.Set<org.bukkit.plugin.RegisteredListener>>
            createRegisteredListeners(org.bukkit.event.Listener listener, org.bukkit.plugin.Plugin owner) { throw denied(); }
        public void enablePlugin(org.bukkit.plugin.Plugin owner) { throw denied(); }
        public void disablePlugin(org.bukkit.plugin.Plugin owner) { throw denied(); }
        private UnsupportedOperationException denied() { return new UnsupportedOperationException("No plugin loader operations admitted"); }
    }

    public static void main(String[] args) throws Exception {
        boolean worker = args.length == 1 && args[0].equals("--worker");
        if ((!worker && args.length != 0) || !new File("/probe/plugins/Vault.jar").isFile() || new File("/proc/self").exists()
                || new File("/workspace").exists() || new File("/home").exists() ||
                !System.getenv().keySet().equals(java.util.Set.of("PATH", "HOME", "LANG", "LD_LIBRARY_PATH")))
            throw new IllegalStateException("Pinned Vault must run inside confined launcher");
        var archive = new File("/probe/plugins/Vault.jar");
        var data = new File("/probe/plugins/Vault");
        var main = PaperPinnedVaultLoader.OWNED_MAIN;
        var api = JavaPlugin.class.getClassLoader();
        var primary = Thread.currentThread();
        var wire = System.out;
        if (worker) System.setOut(System.err);
        if (worker) {
            requireFrame("HELLO J0-1");
            wire.println("OK READY");
            requireFrame("LOAD");
        }
        var logger = Logger.getLogger("MoreCorePinnedVaultProbe");
        PluginDescriptionFile description;
        try (var zip = new java.util.zip.ZipFile(archive); var in = zip.getInputStream(zip.getEntry("plugin.yml"))) {
            description = new PluginDescriptionFile(in);
        }
        if (!"1.7.3-b131".equals(description.getVersion())) throw new IllegalStateException("Vault descriptor");
        var services = new BukkitServicesHost(api);
        var commands = new BukkitCommandsHost(api);
        final class Scope {
            JavaPlugin owner;
            ServicesManager view;
            PaperOwnedTickScheduler ticks;
            PaperOwnedPluginManager plugins;
            ServicesManager serviceView() {
                if (owner == null || view == null ||
                        Thread.currentThread().getContextClassLoader() != owner.getClass().getClassLoader())
                    throw new IllegalStateException("No owned Paper service route");
                return view;
            }
        }
        var scope = new Scope();
        try (var capability = new PaperLifecycleCapability(api)) {
            var server = (Server) Proxy.newProxyInstance(api, new Class<?>[] {Server.class},
                (self, method, values) -> switch (method.getName()) {
                    case "getUnsafe" -> capability.unsafeValues();
                    case "getLogger" -> logger;
                    case "isPrimaryThread" -> Thread.currentThread() == primary;
                    case "getServicesManager" -> scope.serviceView();
                    case "getPluginManager" -> {
                        scope.serviceView();
                        yield scope.plugins.view();
                    }
                    case "getScheduler" -> {
                        scope.serviceView(); // Same exact owner/TCCL gate as the service route.
                        yield scope.ticks.view();
                    }
                    case "getPluginCommand" -> scope.owner == null ? null :
                        (PluginCommand) commands.forOwner(scope.owner, (String) values[0]);
                    case "getName" -> "MoreCorePinnedVaultProbe";
                    case "getVersion" -> "MoreCore local API probe";
                    case "getBukkitVersion" -> "1.21.11-R0.1-SNAPSHOT";
                    default -> throw new UnsupportedOperationException("Server method not admitted: " + method.getName());
                });
            Bukkit.setServer(server);
            try (var loader = new PaperPinnedVaultLoader(server, description, archive, data, logger)) {
                var old = Thread.currentThread().getContextClassLoader();
                Thread.currentThread().setContextClassLoader(loader);
                try {
                    capability.begin(loader);
                    try {
                        loader.loadClass(main, false, true, false);
                        throw new AssertionError("global lookup admitted");
                    } catch (ClassNotFoundException expected) { }
                    try {
                        loader.loadClass(main, false, false, true);
                        throw new AssertionError("library lookup admitted");
                    } catch (ClassNotFoundException expected) { }
                    try {
                        loader.loadClass(PaperPinnedVaultProbe.class.getName());
                        throw new AssertionError("ambient application class admitted");
                    } catch (ClassNotFoundException expected) { }
                    var klass = loader.loadClass(main, false, false, false).asSubclass(JavaPlugin.class);
                    System.out.println("PASS: genuine Vault main class defined");
                    var plugin = klass.getConstructor().newInstance();
                    capability.seal(plugin);
                    System.out.println("PASS: genuine Vault constructor and server binding");
                    if (plugin.getServer() != server || plugin.getDescription() != description
                            || plugin.getPluginMeta() != description || !(plugin.getPluginLoader() instanceof InertPluginLoader)
                            || plugin.getLogger() != logger || !plugin.getDataFolder().equals(data))
                        throw new AssertionError("JavaPlugin binding differs");
                    try {
                        loader.init(plugin);
                        throw new AssertionError("duplicate init accepted");
                    } catch (IllegalStateException expected) { }
                    var output = new ArrayList<String>();
                    var op = sender(api, true, output);
                    var guest = sender(api, false, output);
                    var empty = new String[0];
                    scope.owner = plugin;
                    scope.view = (ServicesManager) services.admit(plugin);
                    scope.ticks = new PaperOwnedTickScheduler(plugin);
                    var updates = org.bukkit.configuration.file.YamlConfiguration.loadConfiguration(
                        new File(data, "config.yml"));
                    var metrics = org.bukkit.configuration.file.YamlConfiguration.loadConfiguration(
                        new File(data.getParentFile(), "bStats/config.yml"));
                    if (!updates.isBoolean("update-check") || updates.getBoolean("update-check", true) ||
                            !metrics.isBoolean("enabled") || metrics.getBoolean("enabled", true) ||
                            !"00000000-0000-4000-8000-000000000001".equals(metrics.getString("serverUuid")))
                        throw new IllegalStateException("Disabled updater and metrics configs are mandatory");
                    scope.ticks.permitOneInactiveTimer("net.milkbowl.vault.Vault$1$1");
                    scope.plugins = new PaperOwnedPluginManager(plugin);
                    var retainedManager = scope.plugins.view();
                    var retainedView = scope.view;
                    try {
                        commands.stage(plugin, List.of(
                            new BukkitCommandsHost.Declaration("vault-info", "vault.admin", true),
                            new BukkitCommandsHost.Declaration("vault-convert", "vault.admin", false)));
                        expect(commands.dispatch(op, "vault-info", empty), BukkitCommandsHost.Result.UNKNOWN);
                        plugin.onLoad();
                        System.out.println("PASS: genuine Vault onLoad");
                        if (worker) {
                            wire.println("OK LOAD");
                            requireFrame("ENABLE");
                        }
                        plugin.setEnabled(true);
                        if (!plugin.isEnabled() || org.bukkit.event.HandlerList.getRegisteredListeners(plugin).size() != 2)
                            throw new AssertionError("Vault did not enable/register both events");
                        System.out.println("PASS: genuine Vault onEnable and both event registrations");
                        scope.ticks.tick();
                        var named = retainedManager.getPermission("vault.update");
                        if (named == null || named.getDefault() != org.bukkit.permissions.PermissionDefault.OP)
                            throw new AssertionError("Vault startup permission absent");
                        System.out.println("PASS: genuine Vault startup tick and exact permission");
                        commands.publish(plugin);
                        if (worker) {
                            wire.println("OK ENABLE");
                            while (true) {
                                var request = frame();
                                if (request.equals("DISABLE")) break;
                                if (request.equals("REGISTERED")) {
                                    wire.println("OK REGISTERED vault-info");
                                    continue;
                                }
                                if (!request.equals("COMMAND vault-info OP") && !request.equals("COMMAND vault-info GUEST"))
                                    throw new IllegalStateException("Unadmitted Vault frame");
                                var messages = new ArrayList<String>();
                                var result = commands.dispatch(sender(api, request.endsWith(" OP"), messages),
                                    "vault-info", empty);
                                if (result == BukkitCommandsHost.Result.DENIED) {
                                    wire.println("OK DENIED");
                                } else {
                                    expect(result, BukkitCommandsHost.Result.HANDLED);
                                    byte[] payload = String.join("\n", messages).getBytes(java.nio.charset.StandardCharsets.UTF_8);
                                    if (payload.length < 1 || payload.length > 512 || messages.size() > 8)
                                        throw new IllegalStateException("Vault reply is not bounded");
                                    wire.println("OK COMMAND " + java.util.HexFormat.of().formatHex(payload));
                                }
                            }
                        } else {
                        expect(commands.dispatch(guest, "vault-info", empty), BukkitCommandsHost.Result.DENIED);
                        expect(commands.dispatch(op, "vault-convert", empty), BukkitCommandsHost.Result.UNKNOWN);
                        if (!output.isEmpty()) throw new AssertionError("denied/unexposed command invoked");
                        Thread.currentThread().setContextClassLoader(old);
                        try {
                            try {
                                server.getServicesManager();
                                throw new AssertionError("ambient service route admitted");
                            } catch (IllegalStateException expected) { }
                            try {
                                retainedManager.getPermission("vault.update");
                                throw new AssertionError("ambient PluginManager access admitted");
                            } catch (IllegalStateException expected) { }
                            expect(commands.dispatch(op, "vault-info", empty), BukkitCommandsHost.Result.HANDLED);
                            if (Thread.currentThread().getContextClassLoader() != old)
                                throw new AssertionError("dispatch did not restore host loader");
                        } finally {
                            Thread.currentThread().setContextClassLoader(loader);
                        }
                        if (output.stream().noneMatch(line -> line.contains("1.7.3"))) throw new AssertionError(output);
                        System.out.println("PASS: /vault-info response: " + output);
                        }
                    } finally {
                        commands.retire(plugin);
                        try {
                            if (plugin.isEnabled()) {
                                plugin.setEnabled(false);
                                System.out.println("PASS: genuine Vault onDisable");
                            }
                        } finally {
                            scope.plugins.retire();
                            scope.ticks.retire();
                            services.retire(plugin);
                            scope.view = null;
                            scope.owner = null;
                        }
                    }
                    if (plugin.isEnabled()) throw new AssertionError("disable");
                    expect(commands.dispatch(op, "vault-info", empty), BukkitCommandsHost.Result.UNKNOWN);
                    if (!org.bukkit.event.HandlerList.getRegisteredListeners(plugin).isEmpty())
                        throw new AssertionError("retired global handler list retains owner");
                    try {
                        retainedManager.getPermission("vault.update");
                        throw new AssertionError("retired permission view");
                    } catch (IllegalStateException expected) { }
                    try {
                        retainedView.getRegistrations(java.util.function.Supplier.class);
                        throw new AssertionError("retired service view remained functional");
                    } catch (IllegalStateException expected) { }

                    if (worker) {
                        wire.println("OK DISABLE");
                        requireFrame("REGISTERED");
                        wire.println("OK REGISTERED");
                        requireFrame("STOP");
                        wire.println("OK STOP");
                    }
                } finally {
                    Thread.currentThread().setContextClassLoader(old);
                }
            }
        }
        System.out.println("PASS: pinned genuine Vault command and lifecycle");
    }
    private static String frame() throws java.io.IOException {
        var line = new StringBuilder();
        for (int c; (c = System.in.read()) >= 0; ) {
            if (c == '\n') return line.toString();
            if (c < 32 || c > 126 || line.length() >= 96)
                throw new java.io.IOException("Invalid Vault frame");
            line.append((char) c);
        }
        throw new java.io.EOFException("Truncated Vault IPC");
    }

    private static void requireFrame(String expected) throws java.io.IOException {
        if (!frame().equals(expected)) throw new java.io.IOException("Wrong Vault lifecycle frame");
    }

    private static void expect(BukkitCommandsHost.Result actual, BukkitCommandsHost.Result expected) {
        if (actual != expected) throw new AssertionError(actual + " != " + expected);
    }

    private static CommandSender sender(ClassLoader api, boolean op, List<String> output) {
        return (CommandSender) Proxy.newProxyInstance(api, new Class<?>[] {CommandSender.class},
            (self, method, values) -> switch (method.getName()) {
                case "hasPermission" -> op && values.length == 1 && "vault.admin".equals(values[0]);
                case "sendMessage" -> {
                    if (values.length != 1 || !(values[0] instanceof String text))
                        throw new UnsupportedOperationException("Unadmitted message shape");
                    output.add(text);
                    yield null;
                }
                default -> throw new UnsupportedOperationException("Sender method not admitted: " + method.getName());
            });
    }
}
