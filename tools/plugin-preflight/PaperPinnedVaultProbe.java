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
            boolean permissionFixture; // Enabled only during the one-shot read-only probe.
            SelfPermissionSnapshot selfPermission;
            void requireSelfPermission(SelfPermissionSnapshot expected) {
                serviceView();
                if (selfPermission != expected || Thread.currentThread() != primary)
                    throw new IllegalStateException("No matching self permission snapshot");
            }
            void requirePermissionFixture() {
                serviceView();
                if (worker || !permissionFixture || Thread.currentThread() != primary)
                    throw new IllegalStateException("No owned permission snapshot");
            }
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
                    case "getPlayer" -> {
                        if (!java.util.Arrays.equals(method.getParameterTypes(), new Class<?>[] {String.class}))
                            throw new UnsupportedOperationException("Only a string snapshot lookup is admitted");
                        if (scope.selfPermission != null) {
                            final var request = scope.selfPermission;
                            scope.requireSelfPermission(request);
                            yield selfPermissionPlayer(api, (String) values[0], request,
                                () -> scope.requireSelfPermission(request));
                        }
                        scope.requirePermissionFixture();
                        yield permissionFixturePlayer(api, (String) values[0], scope::requirePermissionFixture);
                    }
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
                    Class<?> probeEconomy = null;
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
                            long lastSelfPermission = 0;
                            while (true) {
                                var request = frame();
                                if (request.equals("DISABLE")) break;
                                if (request.equals("REGISTERED")) {
                                    wire.println("OK REGISTERED vault-info");
                                    continue;
                                }
                                if (request.startsWith("SELF-PERM ")) {
                                    var fields = request.split(" ", -1);
                                    if (fields.length != 3 || !fields[1].matches("[1-9][0-9]{0,18}") ||
                                            !(fields[2].equals("0") || fields[2].equals("1")))
                                        throw new IllegalStateException("Invalid self permission frame");
                                    long sequence = Long.parseLong(fields[1]);
                                    if (sequence <= lastSelfPermission)
                                        throw new IllegalStateException("Non-increasing self permission sequence");
                                    lastSelfPermission = sequence;
                                    scope.selfPermission = new SelfPermissionSnapshot(fields[2].equals("1"));
                                    final boolean allowed;
                                    try {
                                        allowed = readSelfPermission(loader, plugin, retainedView);
                                    } finally {
                                        scope.selfPermission = null;
                                    }
                                    wire.println("OK SELF-PERM " + sequence + " " + (allowed ? "1" : "0"));
                                    continue;
                                }
                                final boolean operator = !request.equals("COMMAND vault-info GUEST");
                                final int online = operator ? readHostOnline(request) : -1;
                                var messages = new ArrayList<String>();
                                var result = commands.dispatch(sender(api, operator, messages),
                                    "vault-info", empty);
                                if (result == BukkitCommandsHost.Result.DENIED) {
                                    wire.println("OK DENIED");
                                } else {
                                    expect(result, BukkitCommandsHost.Result.HANDLED);
                                    byte[] payload = String.join("\n", messages).getBytes(java.nio.charset.StandardCharsets.UTF_8);
                                    if (payload.length < 1 || payload.length > 512 || messages.size() > 8)
                                        throw new IllegalStateException("Vault reply is not bounded");
                                    wire.println("OK SNAPSHOT " + online + " OK COMMAND " +
                                        java.util.HexFormat.of().formatHex(payload));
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
                        scope.permissionFixture = true;
                        org.bukkit.entity.Player retainedPlayer;
                        try {
                            retainedPlayer = readOnlyPermissionProbe(loader, plugin, retainedView, server);
                        } finally {
                            scope.permissionFixture = false;
                        }
                        try {
                            retainedPlayer.hasPermission("fixture.mine");
                            throw new AssertionError("Retained player kept reading after snapshot closed");
                        } catch (IllegalStateException expected) { }
                        try {
                            server.getPlayer("fixture-miner");
                            throw new AssertionError("Snapshot lookup after closure admitted");
                        } catch (IllegalStateException expected) { }
                        org.bukkit.entity.Player previous = null;
                        for (boolean allowed : new boolean[] {true, false, true}) {
                            var snapshot = new SelfPermissionSnapshot(allowed);
                            scope.selfPermission = snapshot;
                            try {
                                if (previous != null) {
                                    try {
                                        previous.hasPermission("vault.admin");
                                        throw new AssertionError("Previous lookup survived a new snapshot");
                                    } catch (IllegalStateException expected) { }
                                }
                                if (readSelfPermission(loader, plugin, retainedView) != allowed)
                                    throw new AssertionError("Genuine Vault returned a different self permission");
                                previous = server.getPlayer(SELF_PERMISSION_PLAYER);
                                if (previous == null || previous.hasPermission("vault.update") ||
                                        server.getPlayer("fixture-miner") != null)
                                    throw new AssertionError("Self permission snapshot exposed other data");
                            } finally {
                                scope.selfPermission = null;
                            }
                        }
                        try {
                            previous.hasPermission("vault.admin");
                            throw new AssertionError("Self permission survived its request");
                        } catch (IllegalStateException expected) { }
                        System.out.println("PASS: genuine Vault reads a fixed request-scoped self permission; stale players refused");
                        probeEconomy = readOnlyEconomyProbe(loader, plugin, retainedView, commands, op, output);
                        }
                    } finally {
                        commands.retire(plugin);
                        try {
                            if (plugin.isEnabled()) {
                                plugin.setEnabled(false);
                                if (probeEconomy != null && !retainedView.getRegistrations(probeEconomy).isEmpty())
                                    throw new AssertionError("Vault onDisable did not unregister the fixture providers");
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
    private static final String SELF_PERMISSION_PLAYER = "fixture-self";
    private record SelfPermissionSnapshot(boolean allowed) { }

    private static org.bukkit.entity.Player selfPermissionPlayer(ClassLoader api, String name,
            SelfPermissionSnapshot request, Runnable gate) {
        if (!SELF_PERMISSION_PLAYER.equals(name)) return null;
        var player = org.bukkit.entity.Player.class;
        return player.cast(Proxy.newProxyInstance(api, new Class<?>[] {player}, (self, method, values) -> {
            gate.run();
            if (method.equals(player.getMethod("hasPermission", String.class)))
                return request.allowed() && "vault.admin".equals(values[0]);
            throw new UnsupportedOperationException("Not a self permission snapshot method: " + method.getName());
        }));
    }

    private static boolean readSelfPermission(ClassLoader loader, JavaPlugin plugin, ServicesManager view)
            throws ReflectiveOperationException {
        var permission = Class.forName("net.milkbowl.vault.permission.Permission", false, loader);
        var selected = requireSuperPerms(loader, plugin, view, permission);
        var has = permission.getMethod("playerHas", String.class, String.class, String.class);
        return (boolean) has.invoke(selected, "fixture-world", SELF_PERMISSION_PLAYER, "vault.admin");
    }

    private static Object requireSuperPerms(ClassLoader loader, JavaPlugin plugin, ServicesManager view,
            Class<?> permission) {
        var provider = view.getRegistration(permission);
        if (permission.getClassLoader() != loader || provider == null || provider.getPlugin() != plugin ||
                provider.getProvider().getClass().getClassLoader() != loader ||
                !provider.getProvider().getClass().getName().equals(
                    "net.milkbowl.vault.permission.plugins.Permission_SuperPerms"))
            throw new AssertionError("Expected genuine registered Vault SuperPerms");
        return provider.getProvider();
    }

    /** Immutable, temporary probe records, never live players or an operator-rights route. */
    private static org.bukkit.entity.Player permissionFixturePlayer(ClassLoader api, String name, Runnable gate) {
        final var permission = "fixture-miner".equals(name) ? java.util.Set.of("fixture.mine") :
            "fixture-guest".equals(name) ? java.util.Set.<String>of() : null;
        if (permission == null) return null;
        var player = org.bukkit.entity.Player.class;
        return player.cast(Proxy.newProxyInstance(api, new Class<?>[] {player}, (self, method, values) -> {
            gate.run();
            if (method.equals(player.getMethod("hasPermission", String.class)))
                return values[0] instanceof String node && permission.contains(node);
            throw new UnsupportedOperationException("Not a read-only permission snapshot method: " + method.getName());
        }));
    }

    private static org.bukkit.entity.Player readOnlyPermissionProbe(ClassLoader loader, JavaPlugin plugin,
            ServicesManager view, Server server) throws ReflectiveOperationException {
        var permission = Class.forName("net.milkbowl.vault.permission.Permission", false, loader);
        var selected = requireSuperPerms(loader, plugin, view, permission);
        var has = permission.getMethod("playerHas", String.class, String.class, String.class);
        if (!Boolean.TRUE.equals(has.invoke(selected, "fixture-world", "fixture-miner", "fixture.mine")) ||
                !Boolean.FALSE.equals(has.invoke(selected, "fixture-world", "fixture-miner", "fixture.admin")) ||
                !Boolean.FALSE.equals(has.invoke(selected, "fixture-world", "fixture-guest", "fixture.mine")) ||
                !Boolean.FALSE.equals(has.invoke(selected, "fixture-world", "fixture-missing", "fixture.mine")))
            throw new AssertionError("SuperPerms decision differed from the immutable snapshot");
        var add = permission.getMethod("playerAdd", String.class, String.class, String.class);
        var remove = permission.getMethod("playerRemove", String.class, String.class, String.class);
        if (!Boolean.FALSE.equals(add.invoke(selected, "fixture-world", "fixture-guest", "fixture.mine")) ||
                !Boolean.FALSE.equals(remove.invoke(selected, "fixture-world", "fixture-miner", "fixture.mine")) ||
                !Boolean.FALSE.equals(has.invoke(selected, "fixture-world", "fixture-guest", "fixture.mine")) ||
                !Boolean.TRUE.equals(has.invoke(selected, "fixture-world", "fixture-miner", "fixture.mine")))
            throw new AssertionError("Unexpected permission mutation");
        var retained = server.getPlayer("fixture-miner");
        try {
            retained.setOp(true);
            throw new AssertionError("Snapshot admitted a mutable player operation");
        } catch (UnsupportedOperationException expected) { }
        Thread.currentThread().setContextClassLoader(PaperPinnedVaultProbe.class.getClassLoader());
        try {
            try {
                retained.hasPermission("fixture.mine");
                throw new AssertionError("Ambient loader consumed the owned snapshot");
            } catch (IllegalStateException expected) { }
        } finally {
            Thread.currentThread().setContextClassLoader(loader);
        }
        System.out.println("PASS: genuine Vault SuperPerms reads an immutable snapshot and refuses permission changes");
        return retained;
    }

    /** One-shot witness only; not available in the MoreCore worker or player economy. */
    private static <T> Class<T> readOnlyEconomyProbe(ClassLoader loader, JavaPlugin plugin,
            ServicesManager view, BukkitCommandsHost commands, CommandSender op, List<String> output)
            throws ReflectiveOperationException {
        @SuppressWarnings("unchecked")
        var economy = (Class<T>) Class.forName("net.milkbowl.vault.economy.Economy", false, loader);
        if (!economy.isInterface() || economy.getClassLoader() != loader || view.load(economy) != null)
            throw new AssertionError("Expected an isolated genuine Vault Economy from the pinned archive");
        var fallback = fixedProvider(loader, economy, "OwnedReadOnlyFallback", 3.25);
        var selected = fixedProvider(loader, economy, "OwnedReadOnlyEconomy", 17.50);
        view.register(economy, fallback, plugin, org.bukkit.plugin.ServicePriority.Low);
        view.register(economy, selected, plugin, org.bukkit.plugin.ServicePriority.High);
        var registration = view.getRegistration(economy);
        var all = List.copyOf(view.getRegistrations(economy));
        if (registration == null || registration.getPlugin() != plugin || registration.getProvider() != selected ||
                view.load(economy) != selected || all.size() != 2 || all.get(0).getProvider() != selected ||
                all.get(1).getProvider() != fallback)
            throw new AssertionError("Genuine Economy service selection or scope differs");
        var balance = economy.getMethod("getBalance", String.class);
        if (!Double.valueOf(17.50).equals(balance.invoke(registration.getProvider(), "owned-only")))
            throw new AssertionError("Unexpected immutable synthetic balance");
        try {
            balance.invoke(selected, "not-an-owned-account");
            throw new AssertionError("Foreign balance lookup admitted");
        } catch (java.lang.reflect.InvocationTargetException expected) {
            if (!(expected.getCause() instanceof UnsupportedOperationException)) throw expected;
        }

        output.clear();
        expect(commands.dispatch(op, "vault-info", new String[0]), BukkitCommandsHost.Result.HANDLED);
        if (output.stream().noneMatch(line ->
                line.contains("Economy: OwnedReadOnlyEconomy") && line.contains("OwnedReadOnlyFallback")))
            throw new AssertionError("Genuine /vault-info did not discover selected provider: " + output);
        System.out.println("PASS: genuine Vault discovered two scoped Economy providers; selected immutable owned balance 17.5");
        view.unregister(economy, selected);
        view.unregister(economy, selected);
        var remaining = List.copyOf(view.getRegistrations(economy));
        if (remaining.size() != 1 || remaining.get(0).getProvider() != fallback ||
                view.load(economy) != fallback ||
                !Double.valueOf(3.25).equals(balance.invoke(fallback, "owned-only")))
            throw new AssertionError("Removing the selected provider must preserve and promote only its fallback");
        output.clear();
        expect(commands.dispatch(op, "vault-info", new String[0]), BukkitCommandsHost.Result.HANDLED);
        if (output.stream().noneMatch(line -> line.contains("Economy: OwnedReadOnlyFallback")) ||
                output.stream().anyMatch(line -> line.contains("OwnedReadOnlyEconomy")))
            throw new AssertionError("Genuine /vault-info did not discover provider withdrawal: " + output);
        System.out.println("PASS: genuine Vault reports only the immutable fallback after exact provider withdrawal");
        return economy;
    }

    private static <T> T fixedProvider(ClassLoader loader, Class<T> type, String name, double balance) {
        return type.cast(Proxy.newProxyInstance(loader, new Class<?>[] {type}, (self, method, values) -> {
            if (Thread.currentThread().getContextClassLoader() != loader)
                throw new IllegalStateException("Economy fixture is not accessible outside the owner loader");
            if (method.getName().equals("getName") && method.getParameterCount() == 0) return name;
            if (method.getName().equals("isEnabled") && method.getParameterCount() == 0) return true;
            if (method.getName().equals("getBalance") && method.getParameterCount() == 1 &&
                    method.getParameterTypes()[0] == String.class && "owned-only".equals(values[0])) return balance;
            throw new UnsupportedOperationException("Economy fixture has no mutating or real-account operations");
        }));
    }

    private static int readHostOnline(String request) {
        final String prefix = "COMMAND vault-info OP ";
        if (!request.startsWith(prefix)) throw new IllegalStateException("Unadmitted Vault frame");
        final var value = request.substring(prefix.length());
        if (!value.matches("0|[1-9][0-9]{0,4}"))
            throw new IllegalStateException("Non-canonical host online count");
        final int count = Integer.parseInt(value);
        if (count > 65535) throw new IllegalStateException("Out-of-range host online count");
        return count;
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
