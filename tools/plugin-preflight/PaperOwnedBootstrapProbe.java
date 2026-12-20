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
public final class PaperOwnedBootstrapProbe {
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

    // Owned test-only finite dialogue. No input can choose a command, sender or argument.
    private static void fixtureFrame(String expected) throws java.io.IOException {
        for (byte octet : (expected + "\n").getBytes(java.nio.charset.StandardCharsets.US_ASCII))
            if (System.in.read() != (octet & 255))
                throw new java.io.IOException("unexpected owned command fixture frame");
    }

    // Fixed first-party fixture only; does not add a PluginManager event route.
    private static void cancellableRegistry(JavaPlugin owner) throws Exception {
        var handlers = new org.bukkit.event.HandlerList();
        var registry = new java.util.HashSet<String>();
        var callbacks = new ArrayList<String>();
        final class Change extends org.bukkit.event.Event implements org.bukkit.event.Cancellable {
            final boolean reject;
            final boolean removing;
            private boolean cancelled;
            Change(boolean reject, boolean removing) {
                this.reject = reject;
                this.removing = removing;
            }
            public org.bukkit.event.HandlerList getHandlers() { return handlers; }
            public boolean isCancelled() { return cancelled; }
            public void setCancelled(boolean value) { cancelled = value; }
        }
        var listener = (org.bukkit.event.Listener) owner;
        var veto = new org.bukkit.plugin.RegisteredListener(listener, (who, raw) -> {
            var change = (Change) raw;
            if (who != listener || registry.contains("owned"))
                throw new AssertionError("event observed a premature or stale entry");
            callbacks.add("check");
            if (change.reject) change.setCancelled(true);
        }, org.bukkit.event.EventPriority.LOW, owner, false);
        var accepted = new org.bukkit.plugin.RegisteredListener(listener, (who, raw) -> {
            if (who != listener || ((Change) raw).isCancelled())
                throw new AssertionError("cancelled event was delivered");
            callbacks.add(((Change) raw).removing ? "removed" : "accepted");
        }, org.bukkit.event.EventPriority.NORMAL, owner, true);
        handlers.register(accepted); // Reverse insertion order: Paper sorts by priority.
        try {
            handlers.register(veto);
            for (boolean reject : new boolean[] {true, false}) {
                var change = new Change(reject, false);
                for (var registered : change.getHandlers().getRegisteredListeners())
                    registered.callEvent(change);
                if (!change.isCancelled() && !registry.add("owned"))
                    throw new AssertionError("duplicate registry entry");
                if (registry.contains("owned") == reject)
                    throw new AssertionError("registry admission did not honor cancellation");
            }
            if (!registry.remove("owned")) throw new AssertionError("missing accepted entry");
            var removed = new Change(false, true);
            for (var registered : removed.getHandlers().getRegisteredListeners())
                registered.callEvent(removed);
            if (!callbacks.equals(List.of("check", "check", "accepted", "check", "removed")))
                throw new AssertionError(callbacks);
        } finally {
            registry.clear();
            handlers.unregister(veto);
            handlers.unregister(accepted);
        }
        if (handlers.getRegisteredListeners().length != 0 || !registry.isEmpty())
            throw new AssertionError("registry fixture did not retire");
        System.out.println("PASS: fixed owned Paper registry observes cancellation and removal order");
    }

    public static void main(String[] args) throws Exception {
        if (args.length != 3 && (args.length != 4 || !args[3].equals("--command-dialogue")))
            throw new IllegalArgumentException("unexpected fixture arguments");
        boolean dialogue = args.length == 4;
        var main = PaperOwnedConfiguredLoader.OWNED_MAIN;
        var api = JavaPlugin.class.getClassLoader();
        var primary = Thread.currentThread();
        var logger = Logger.getLogger("MoreCorePaperStartupProbe");
        var description = new PluginDescriptionFile("MoreCoreStartupProbe", "1.0", main);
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
                    case "getName" -> "MoreCorePaperStartupProbe";
                    case "getVersion" -> "MoreCore local API probe";
                    case "getBukkitVersion" -> "1.21.11-R0.1-SNAPSHOT";
                    default -> throw new UnsupportedOperationException("Server method not admitted: " + method.getName());
                });
            Bukkit.setServer(server);
            var classes = Path.of(args[0]);
            var own = Files.readAllBytes(classes.resolve(main.replace('.', '/') + ".class"));
            try (var loader = new PaperOwnedConfiguredLoader(server, description, new File(args[1]),
                    new File(args[2]), logger, own)) {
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
                        loader.loadClass(PaperOwnedBootstrapProbe.class.getName());
                        throw new AssertionError("ambient application class admitted");
                    } catch (ClassNotFoundException expected) { }
                    var plugin = loader.loadClass(main, false, false, false).asSubclass(JavaPlugin.class)
                        .getConstructor().newInstance();
                    capability.seal(plugin);
                    try {
                        server.getUnsafe().createPluginLifecycleEventManager(plugin, () -> true);
                        throw new AssertionError("constructor grant survived sealing");
                    } catch (IllegalStateException expected) { }
                    if (plugin.getServer() != server || plugin.getDescription() != description
                            || plugin.getPluginMeta() != description || !(plugin.getPluginLoader() instanceof InertPluginLoader)
                            || plugin.getLogger() != logger || !plugin.getDataFolder().equals(new File(args[2])))
                        throw new AssertionError("JavaPlugin binding differs");
                    try {
                        loader.init(plugin);
                        throw new AssertionError("duplicate init accepted");
                    } catch (IllegalStateException expected) { }
                    var stage = plugin.getClass().getMethod("stage");
                    var output = new ArrayList<String>();
                    var op = sender(api, true, output);
                    var guest = sender(api, false, output);
                    var empty = new String[0];
                    scope.owner = plugin;
                    scope.view = (ServicesManager) services.admit(plugin);
                    scope.ticks = new PaperOwnedTickScheduler(plugin);
                    var updates = org.bukkit.configuration.file.YamlConfiguration.loadConfiguration(
                        new File(args[2], "config.yml"));
                    var metrics = org.bukkit.configuration.file.YamlConfiguration.loadConfiguration(
                        new File(new File(args[2]).getParentFile(), "bStats/config.yml"));
                    if (!updates.isBoolean("update-check") || updates.getBoolean("update-check", true) ||
                            !metrics.isBoolean("enabled") || metrics.getBoolean("enabled", true) ||
                            !"00000000-0000-4000-8000-000000000001".equals(metrics.getString("serverUuid")))
                        throw new IllegalStateException("Disabled updater and metrics configs are mandatory");
                    scope.ticks.permitOneInactiveTimer(main);
                    scope.plugins = new PaperOwnedPluginManager(plugin);
                    var retainedManager = scope.plugins.view();
                    var retainedView = scope.view;
                    var startupType = org.bukkit.event.server.ServerLoadEvent.class;
                    var startupHandlers = org.bukkit.event.server.ServerLoadEvent.getHandlerList();
                    var startupCallback = plugin.getClass().getMethod("started", startupType);
                    var startup = new org.bukkit.plugin.RegisteredListener((org.bukkit.event.Listener) plugin,
                        (listener, event) -> {
                            if (listener != plugin || Thread.currentThread() != primary ||
                                    Thread.currentThread().getContextClassLoader() != loader)
                                throw new AssertionError("foreign startup delivery");
                            try {
                                startupCallback.invoke(plugin, startupType.cast(event));
                            } catch (ReflectiveOperationException error) {
                                throw new org.bukkit.event.EventException(error);
                            }
                        }, org.bukkit.event.EventPriority.MONITOR, plugin, false);
                    try {
                        commands.stage(plugin, List.of(
                            new BukkitCommandsHost.Declaration("vault-info", "vault.admin", true),
                            new BukkitCommandsHost.Declaration("vault-report", "vault.admin", true),
                            new BukkitCommandsHost.Declaration("vault-convert", "vault.admin", false)));
                        expect(commands.dispatch(op, "vault-info", empty), BukkitCommandsHost.Result.UNKNOWN);
                        if (!stage.invoke(plugin).equals(0)) throw new AssertionError("initial");
                        plugin.onLoad();
                        if (!stage.invoke(plugin).equals(1)) throw new AssertionError("load callback");
                        plugin.setEnabled(true);
                        if (!plugin.isEnabled() || !stage.invoke(plugin).equals(2)) throw new AssertionError("enable");
                        expect(commands.dispatch(op, "vault-info", empty), BukkitCommandsHost.Result.UNKNOWN);
                        var service = scope.view.getRegistration(java.util.function.Supplier.class);
                        if (service == null || service.getPlugin() != plugin ||
                                !service.getProvider().get().equals("owned permission service"))
                            throw new AssertionError("real registered service");
                        var handlers = org.bukkit.event.HandlerList.getRegisteredListeners(plugin);
                        if (handlers.size() != 2) throw new AssertionError("event registration");
                        var event = new org.bukkit.event.server.PluginEnableEvent(plugin);
                        var enableHandlers = event.getHandlers().getRegisteredListeners();
                        if (enableHandlers.length != 1 || enableHandlers[0].getPriority() != org.bukkit.event.EventPriority.MONITOR)
                            throw new AssertionError("event handler identity");
                        enableHandlers[0].callEvent(event);
                        if (!plugin.getClass().getMethod("enableEvents").invoke(plugin).equals(1))
                            throw new AssertionError("actual event callback");
                        var taskRuns = plugin.getClass().getMethod("taskRuns");
                        if (!taskRuns.invoke(plugin).equals(0)) throw new AssertionError("ran inline");
                        scope.ticks.tick();
                        var permission = retainedManager.getPermission("vault.update");
                        if (permission == null || permission.getDefault() != org.bukkit.permissions.PermissionDefault.OP ||
                                retainedManager.getPermission("foreign.admin") != null)
                            throw new AssertionError("owned exact permission missing");
                        if (!taskRuns.invoke(plugin).equals(1)) throw new AssertionError("first host tick");
                        scope.ticks.tick();
                        if (!taskRuns.invoke(plugin).equals(2)) throw new AssertionError("next tick deferral");
                        // Trusted fixture only: never publish a new PluginManager registration route.
                        if (startupHandlers.getRegisteredListeners().length != 0)
                            throw new AssertionError("unexpected startup listener");
                        startupHandlers.register(startup);
                        var startupEvent = new org.bukkit.event.server.ServerLoadEvent(
                            org.bukkit.event.server.ServerLoadEvent.LoadType.STARTUP);
                        var startupListeners = startupHandlers.getRegisteredListeners();
                        if (startupListeners.length != 1 || startupListeners[0] != startup ||
                                startupListeners[0].getPlugin() != plugin)
                            throw new AssertionError("startup registration identity");
                        startupListeners[0].callEvent(startupEvent);
                        if (!plugin.getClass().getMethod("startupEvents").invoke(plugin).equals(1))
                            throw new AssertionError("expected exactly one startup callback");
                        commands.publish(plugin);
                        var echoCalls = plugin.getClass().getMethod("echoCalls");
                        var exactArgs = new String[] {"alpha beta", "", "снег"};
                        if (dialogue) fixtureFrame("1 vault-report guest");
                        expect(commands.dispatch(guest, "vault-report", exactArgs), BukkitCommandsHost.Result.DENIED);
                        if (dialogue) System.out.println("OWNED 1 DENIED vault-report");
                        if (!echoCalls.invoke(plugin).equals(0)) throw new AssertionError("denied label invoked");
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
                            if (dialogue) fixtureFrame("2 vault-info owner");
                            expect(commands.dispatch(op, "vault-info", empty), BukkitCommandsHost.Result.HANDLED);
                            if (dialogue) System.out.println("OWNED 2 HANDLED vault-info");
                            if (Thread.currentThread().getContextClassLoader() != old)
                                throw new AssertionError("dispatch did not restore host loader");
                        } finally {
                            Thread.currentThread().setContextClassLoader(loader);
                        }
                        if (!output.equals(List.of("owned permission service"))) throw new AssertionError(output);
                        if (!dialogue) cancellableRegistry(plugin);
                        if (dialogue) fixtureFrame("3 vault-report owner");
                        expect(commands.dispatch(op, "vault-report", exactArgs), BukkitCommandsHost.Result.HANDLED);
                        if (dialogue) System.out.println("OWNED 3 HANDLED vault-report");
                        if (!echoCalls.invoke(plugin).equals(1) ||
                                !output.equals(List.of("owned permission service", "vault-report: 3")) ||
                                !java.util.Arrays.equals(exactArgs, new String[] {"alpha beta", "", "снег"}))
                            throw new AssertionError("owned echo argv, invocation count or copy");
                    } finally {
                        startupHandlers.unregister(startup);
                        commands.retire(plugin);
                        try {
                            if (plugin.isEnabled()) plugin.setEnabled(false);
                        } finally {
                            scope.plugins.retire();
                            scope.ticks.retire();
                            services.retire(plugin);
                            scope.view = null;
                            scope.owner = null;
                        }
                    }
                    if (plugin.isEnabled() || !stage.invoke(plugin).equals(3)) throw new AssertionError("disable");
                    if (startupHandlers.getRegisteredListeners().length != 0 ||
                            !plugin.getClass().getMethod("startupEvents").invoke(plugin).equals(1))
                        throw new AssertionError("startup listener survived retirement");
                    expect(commands.dispatch(op, "vault-info", empty), BukkitCommandsHost.Result.UNKNOWN);
                    if (dialogue) fixtureFrame("4 vault-report retired");
                    expect(commands.dispatch(op, "vault-report", new String[] {"alpha beta", "", "снег"}),
                        BukkitCommandsHost.Result.UNKNOWN);
                    if (!plugin.getClass().getMethod("echoCalls").invoke(plugin).equals(1))
                        throw new AssertionError("retired label invoked");
                    if (dialogue) {
                        if (System.in.read() != -1) throw new java.io.IOException("extra owned fixture input");
                        System.out.println("OWNED 4 UNKNOWN vault-report");
                    }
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

                } finally {
                    Thread.currentThread().setContextClassLoader(old);
                }
            }
        }
        System.out.println("PASS: same owned Paper constructor and STARTUP callback; grant and listener retired");
        System.out.println("PASS: official Paper API normal constructor, binding, owned command/service/scheduler/event/permission ABI and retirement");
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
