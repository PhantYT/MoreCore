// Genuine Paper API fixture only. No plugin loader, player data, scheduling or runtime switch.
import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Function;
import org.bukkit.Bukkit;
import org.bukkit.Server;
import org.bukkit.command.ConsoleCommandSender;
import org.bukkit.event.EventException;
import org.bukkit.event.EventPriority;
import org.bukkit.event.HandlerList;
import org.bukkit.event.Listener;
import org.bukkit.event.server.ServerLoadEvent;
import org.bukkit.plugin.Plugin;
import org.bukkit.plugin.RegisteredListener;
import io.papermc.paper.threadedregions.scheduler.AsyncScheduler;
import io.papermc.paper.threadedregions.scheduler.GlobalRegionScheduler;
import io.papermc.paper.threadedregions.scheduler.RegionScheduler;
import io.papermc.paper.threadedregions.scheduler.ScheduledTask;

public final class PaperOwnedStartupWitness {
    public static final class BuildInfo implements io.papermc.paper.ServerBuildInfo {
        public net.kyori.adventure.key.Key brandId() {
            return net.kyori.adventure.key.Key.key("morecore", "owned-probe");
        }
        public boolean isBrandCompatible(net.kyori.adventure.key.Key value) { return brandId().equals(value); }
        public String brandName() { return "MoreCore owned startup witness"; }
        public String minecraftVersionId() { return "1.21.11"; }
        public String minecraftVersionName() { return minecraftVersionId(); }
        public java.util.OptionalInt buildNumber() { return java.util.OptionalInt.empty(); }
        public java.time.Instant buildTime() { return java.time.Instant.EPOCH; }
        public java.util.Optional<String> gitBranch() { return java.util.Optional.empty(); }
        public java.util.Optional<String> gitCommit() { return java.util.Optional.empty(); }
        public String asString(StringRepresentation mode) { return brandName(); }
    }

    private static <T> T seal(Class<T> type, Function<String, Object> methods) {
        return type.cast(Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[] {type},
            (self, method, args) -> methods.apply(method.getName())));
    }

    private static UnsupportedOperationException unsupported(String name) {
        return new UnsupportedOperationException("Not admitted by owned startup witness: " + name);
    }

    @SuppressWarnings({"removal", "deprecation"})
    private static final class Identity extends org.bukkit.plugin.PluginBase {
        private final org.bukkit.plugin.PluginDescriptionFile description;
        Identity(String name) { description = new org.bukkit.plugin.PluginDescriptionFile(name, "1", Identity.class.getName()); }
        @Override public org.bukkit.plugin.PluginDescriptionFile getDescription() { return description; }
        @Override public io.papermc.paper.plugin.configuration.PluginMeta getPluginMeta() { return description; }
        @Override public java.io.File getDataFolder() { throw unsupported("getDataFolder"); }
        @Override public org.bukkit.configuration.file.FileConfiguration getConfig() { throw unsupported("getConfig"); }
        @Override public java.io.InputStream getResource(String name) { throw unsupported("getResource"); }
        @Override public void saveConfig() { throw unsupported("saveConfig"); }
        @Override public void saveDefaultConfig() { throw unsupported("saveDefaultConfig"); }
        @Override public void saveResource(String name, boolean replace) { throw unsupported("saveResource"); }
        @Override public void reloadConfig() { throw unsupported("reloadConfig"); }
        @Override public org.bukkit.plugin.PluginLoader getPluginLoader() { throw unsupported("getPluginLoader"); }
        @Override public Server getServer() { throw unsupported("getServer"); }
        @Override public boolean isEnabled() { return true; }
        @Override public void onDisable() { throw unsupported("onDisable"); }
        @Override public void onLoad() { throw unsupported("onLoad"); }
        @Override public void onEnable() { throw unsupported("onEnable"); }
        @Override public boolean isNaggable() { return false; }
        @Override public void setNaggable(boolean value) { throw unsupported("setNaggable"); }
        @Override public org.bukkit.generator.ChunkGenerator getDefaultWorldGenerator(String world, String id) {
            throw unsupported("getDefaultWorldGenerator");
        }
        @Override public org.bukkit.generator.BiomeProvider getDefaultBiomeProvider(String world, String id) {
            throw unsupported("getDefaultBiomeProvider");
        }
        @Override public java.util.logging.Logger getLogger() { throw unsupported("getLogger"); }
        @Override public boolean onCommand(org.bukkit.command.CommandSender sender, org.bukkit.command.Command command,
                String label, String[] args) { throw unsupported("onCommand"); }
        @Override public List<String> onTabComplete(org.bukkit.command.CommandSender sender, org.bukkit.command.Command command,
                String alias, String[] args) { throw unsupported("onTabComplete"); }
        @Override public io.papermc.paper.plugin.lifecycle.event.LifecycleEventManager<Plugin> getLifecycleManager() {
            throw unsupported("getLifecycleManager");
        }
    }

    private enum Phase { NEW, ENABLED, STARTUP, STARTED, RETIRED }
    private static Scope activeStartup;

    private static final class Scope {
        private final Thread host = Thread.currentThread();
        private final Plugin owner;
        private final Listener startup = new Listener() {};
        private final ConsoleCommandSender console = seal(ConsoleCommandSender.class, name -> { throw unsupported(name); });
        private final List<Ticket> globalTickets = new ArrayList<>();
        private final List<Ticket> asyncTickets = new ArrayList<>();
        private final RegionScheduler region = seal(RegionScheduler.class, name -> { throw unsupported(name); });
        private final GlobalRegionScheduler global = cancelOnly(GlobalRegionScheduler.class, globalTickets);
        private final AsyncScheduler async = cancelOnly(AsyncScheduler.class, asyncTickets);
        private Phase phase = Phase.NEW;
        private int loads;
        private final Server server = seal(Server.class, name -> {
            requireActive();
            return switch (name) {
                case "getRegionScheduler" -> region;
                case "getGlobalRegionScheduler" -> global;
                case "getAsyncScheduler" -> async;
                case "getConsoleSender" -> {
                    if (phase != Phase.STARTUP) throw new IllegalStateException("Console outside startup");
                    yield console;
                }
                default -> throw unsupported(name);
            };
        });
        private final RegisteredListener registration;

        Scope(boolean failStartup) {
            owner = new Identity(failStartup ? "FailingFixture" : "OwnedFixture");
            registration = new RegisteredListener(startup, (listener, event) -> {
                requireActive();
                if (phase != Phase.STARTUP || listener != startup || event.getClass() != ServerLoadEvent.class ||
                        event.isAsynchronous() || ((ServerLoadEvent) event).getType() != ServerLoadEvent.LoadType.STARTUP)
                    throw new IllegalStateException("Foreign or stale startup dispatch");
                HandlerList.unregisterAll(startup);
                if (Bukkit.getConsoleSender() != console) throw new AssertionError("Wrong console capability");
                if (failStartup) throw new EventException("owned startup failure");
                loads++;
            }, EventPriority.NORMAL, owner, false);
        }

        private <T> T cancelOnly(Class<T> type, List<Ticket> tickets) {
            return type.cast(Proxy.newProxyInstance(type.getClassLoader(), new Class<?>[] {type},
                (self, method, args) -> {
                    if (method.equals(type.getMethod("cancelTasks", Plugin.class))) {
                        requireActive();
                        if (args[0] != owner) throw new IllegalArgumentException("Wrong cancellation owner");
                        cancel(tickets);
                        return null;
                    }
                    throw unsupported(method.getName());
                }));
        }

        private void requireHost() {
            if (Thread.currentThread() != host) throw new IllegalStateException("Wrong lifecycle thread");
        }

        private void requireActive() {
            requireHost();
            if (phase != Phase.ENABLED && phase != Phase.STARTUP && phase != Phase.STARTED)
                throw new IllegalStateException("No enabled startup scope");
        }

        void enable() {
            requireHost();
            if (phase != Phase.NEW) throw new IllegalStateException("Duplicate enable");
            ServerLoadEvent.getHandlerList().register(registration);
            phase = Phase.ENABLED;
        }

        void fireStartup() throws EventException {
            requireHost();
            if (phase != Phase.ENABLED || activeStartup != null)
                throw new IllegalStateException("Duplicate, nested or premature STARTUP");
            phase = Phase.STARTUP;
            activeStartup = this;
            try {
                registration.callEvent(new ServerLoadEvent(ServerLoadEvent.LoadType.STARTUP));
                phase = Phase.STARTED;
            } catch (EventException | RuntimeException | Error failure) {
                retire();
                throw failure;
            } finally {
                activeStartup = null;
            }
        }

        void retire() {
            requireHost();
            HandlerList.unregisterAll(startup);
            cancel(globalTickets);
            cancel(asyncTickets);
            phase = Phase.RETIRED;
        }

        private void cancel(List<Ticket> tickets) {
            // Fixed fixture-only ticket data. No callback or live task exists to execute.
            for (var ticket : tickets) if (ticket.getOwningPlugin() == owner) ticket.cancel();
        }
    }

    private static final class Ticket implements ScheduledTask {
        private final Plugin owner;
        private ExecutionState state = ExecutionState.IDLE;
        Ticket(Plugin owner) { this.owner = owner; }
        @Override public Plugin getOwningPlugin() { return owner; }
        @Override public boolean isRepeatingTask() { return false; }
        @Override public ExecutionState getExecutionState() { return state; }
        @Override public CancelledState cancel() {
            if (state == ExecutionState.CANCELLED) return CancelledState.CANCELLED_ALREADY;
            state = ExecutionState.CANCELLED;
            return CancelledState.CANCELLED_BY_CALLER;
        }
    }

    private static void requires(boolean condition) {
        if (!condition) throw new AssertionError();
    }

    public static void main(String[] args) throws Exception {
        var primary = Thread.currentThread();
        var logger = java.util.logging.Logger.getLogger("MoreCorePaperStartupWitness");
        Bukkit.setServer(seal(Server.class, name -> switch (name) {
            case "getName", "getVersion", "getBukkitVersion" -> "MoreCorePaperStartupWitness";
            case "getLogger" -> logger;
            case "isPrimaryThread" -> Thread.currentThread() == primary;
            case "getConsoleSender" -> {
                if (activeStartup == null) throw new IllegalStateException("No owned startup console");
                yield activeStartup.server.getConsoleSender();
            }
            default -> throw unsupported(name);
        }));
        var scope = new Scope(false);
        var foreign = new Identity("OwnedFixture"); // Same name/equals; a distinct owner object.
        try {
            scope.fireStartup();
            throw new AssertionError("STARTUP ran before enable");
        } catch (IllegalStateException expected) { }
        scope.enable();
        requires(scope.server.getRegionScheduler() == scope.region);
        requires(scope.server.getGlobalRegionScheduler() == scope.global);
        requires(scope.server.getAsyncScheduler() == scope.async);
        try {
            scope.global.run(scope.owner, ignored -> { throw new AssertionError("Scheduled callback"); });
            throw new AssertionError("Scheduling admitted");
        } catch (UnsupportedOperationException expected) { }
        var ownedGlobal = new Ticket(scope.owner);
        var ownedAsync = new Ticket(scope.owner);
        var foreignGlobal = new Ticket(foreign);
        scope.globalTickets.addAll(List.of(ownedGlobal, foreignGlobal));
        scope.asyncTickets.add(ownedAsync);
        try {
            scope.global.cancelTasks(foreign);
            throw new AssertionError("Foreign cancellation admitted");
        } catch (IllegalArgumentException expected) { }
        scope.global.cancelTasks(scope.owner);
        scope.async.cancelTasks(scope.owner);
        requires(ownedGlobal.isCancelled() && ownedAsync.isCancelled() && !foreignGlobal.isCancelled());
        scope.fireStartup();
        requires(scope.loads == 1 && HandlerList.getRegisteredListeners(scope.owner).isEmpty());
        try {
            scope.fireStartup();
            throw new AssertionError("Duplicate STARTUP admitted");
        } catch (IllegalStateException expected) { }
        var retained = scope.server.getGlobalRegionScheduler();
        scope.retire();
        try {
            retained.cancelTasks(scope.owner);
            throw new AssertionError("Retained scheduler admitted");
        } catch (IllegalStateException expected) { }
        requires(scope.loads == 1 && !foreignGlobal.isCancelled());

        var failed = new Scope(true);
        var stranded = new Ticket(failed.owner);
        failed.asyncTickets.add(stranded);
        failed.enable();
        try {
            failed.fireStartup();
            throw new AssertionError("Expected owned failure");
        } catch (EventException expected) { }
        requires(failed.phase == Phase.RETIRED && failed.loads == 0 && stranded.isCancelled() &&
            HandlerList.getRegisteredListeners(failed.owner).isEmpty());
        System.out.println("PASS: genuine Paper scheduler access/cancel and one-shot owned STARTUP; no stock plugin loaded.");
    }
}
