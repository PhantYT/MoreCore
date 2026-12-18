// Genuine Paper API fixture only. No plugin loader, player data, scheduling or runtime switch.
import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.List;
import java.util.function.Function;
import org.bukkit.Bukkit;
import org.bukkit.Server;
import org.bukkit.command.ConsoleCommandSender;
import org.bukkit.event.Cancellable;
import org.bukkit.event.Event;
import org.bukkit.event.EventException;
import org.bukkit.event.EventPriority;
import org.bukkit.event.HandlerList;
import org.bukkit.event.Listener;
import org.bukkit.event.server.ServerLoadEvent;
import org.bukkit.plugin.Plugin;
import org.bukkit.plugin.PluginManager;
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

    private static final class RegisterFixtureEvent extends Event implements Cancellable {
        private static final HandlerList HANDLERS = new HandlerList();
        private boolean cancelled;
        @Override public HandlerList getHandlers() { return HANDLERS; }
        @Override public boolean isCancelled() { return cancelled; }
        @Override public void setCancelled(boolean value) { cancelled = value; }
    }

    private static final class UnregisterFixtureEvent extends Event {
        private static final HandlerList HANDLERS = new HandlerList();
        @Override public HandlerList getHandlers() { return HANDLERS; }
    }

    private static final class ExpansionScope {
        private final Scope host;
        private final Listener listener = new Listener() {};
        private final RegisteredListener registerListener;
        private final RegisteredListener unregisterListener;
        private final PluginManager manager;
        private Event admitted;
        private boolean dispatching;
        private boolean registered;
        private boolean closed;
        private int registerEvents;
        private int unregisterEvents;

        ExpansionScope(Scope host, boolean veto, boolean fail) {
            this.host = host;
            requireScope();
            registerListener = new RegisteredListener(listener, (who, event) -> {
                requires(who == listener && !registered);
                registerEvents++;
                if (fail) throw new EventException("owned registration failure");
                ((RegisterFixtureEvent) event).setCancelled(veto);
            }, EventPriority.NORMAL, host.owner, false);
            unregisterListener = new RegisteredListener(listener, (who, event) -> {
                requires(who == listener && !registered);
                unregisterEvents++;
            }, EventPriority.NORMAL, host.owner, false);
            manager = (PluginManager) Proxy.newProxyInstance(PluginManager.class.getClassLoader(),
                new Class<?>[] {PluginManager.class}, (self, method, args) -> {
                    requireScope();
                    if (!method.equals(PluginManager.class.getMethod("callEvent", Event.class)))
                        throw unsupported(method.getName());
                    var event = (Event) args[0];
                    if (admitted == null || event != admitted || event.isAsynchronous() || dispatching)
                        throw new IllegalStateException("Absent, foreign or reentrant expansion event");
                    var allowed = event.getClass() == RegisterFixtureEvent.class ? registerListener :
                        event.getClass() == UnregisterFixtureEvent.class ? unregisterListener : null;
                    if (allowed == null) throw new IllegalStateException("Foreign expansion event type");
                    dispatching = true;
                    try {
                        allowed.callEvent(event);
                    } catch (EventException failure) {
                        throw new IllegalStateException("Owned expansion event failed", failure);
                    } finally {
                        dispatching = false;
                    }
                    return null;
                });
            try {
                RegisterFixtureEvent.HANDLERS.register(registerListener);
                UnregisterFixtureEvent.HANDLERS.register(unregisterListener);
            } catch (RuntimeException | Error failure) {
                close();
                throw failure;
            }
        }

        private void requireScope() {
            host.requireHost();
            if (closed || host.phase != Phase.STARTED) throw new IllegalStateException("No started expansion owner");
        }

        private void emit(Event event) {
            if (admitted != null) throw new IllegalStateException("Another expansion event is active");
            admitted = event;
            try {
                manager.callEvent(event);
            } catch (RuntimeException | Error failure) {
                close();
                throw failure;
            } finally {
                admitted = null;
            }
        }

        boolean register() {
            requireScope();
            if (registered) throw new IllegalStateException("Duplicate expansion registration");
            var event = new RegisterFixtureEvent();
            emit(event);
            requireScope();
            if (event.isCancelled()) return false;
            registered = true;
            return true;
        }

        void unregister() {
            requireScope();
            if (!registered) throw new IllegalStateException("Expansion not registered");
            registered = false;
            emit(new UnregisterFixtureEvent());
        }

        void close() {
            host.requireHost();
            if (closed) return;
            HandlerList.unregisterAll(listener);
            registered = false;
            closed = true;
        }
    }

    private static void expansionEvents(Scope scope) {
        var permitted = new ExpansionScope(scope, false, false);
        try {
            permitted.manager.callEvent(new RegisterFixtureEvent());
            throw new AssertionError("Forged fixture event was admitted");
        } catch (IllegalStateException expected) { }
        requires(permitted.register() && permitted.registered && permitted.registerEvents == 1);
        permitted.unregister();
        requires(!permitted.registered && permitted.unregisterEvents == 1);
        permitted.close();

        var vetoed = new ExpansionScope(scope, true, false);
        requires(!vetoed.register() && !vetoed.registered && vetoed.registerEvents == 1 &&
            vetoed.unregisterEvents == 0);
        vetoed.close();
        try {
            vetoed.manager.callEvent(new UnregisterFixtureEvent());
            throw new AssertionError("Retained expansion manager was admitted");
        } catch (IllegalStateException expected) { }

        var failed = new ExpansionScope(scope, false, true);
        try {
            failed.register();
            throw new AssertionError("Failed event published an expansion");
        } catch (IllegalStateException expected) {
            requires(expected.getCause() instanceof EventException);
        }
        requires(failed.closed && !failed.registered && HandlerList.getRegisteredListeners(scope.owner).isEmpty());
        System.out.println("PASS: genuine Bukkit cancellable owned event gate; veto, removal order and failure cleanup.");
    }

    /** Owned API witness for the two direct viewer-listener bindings, not the shaded Adventure implementation. */
    private static final class AudienceScope {
        private final Scope host;
        private final Listener listener = new Listener() {};
        private final java.util.Set<org.bukkit.entity.Player> viewers =
            java.util.Collections.newSetFromMap(new java.util.IdentityHashMap<>());
        private final org.bukkit.plugin.EventExecutor join = (who, event) ->
            viewers.add(((org.bukkit.event.player.PlayerJoinEvent) event).getPlayer());
        private final org.bukkit.plugin.EventExecutor quit = (who, event) ->
            viewers.remove(((org.bukkit.event.player.PlayerQuitEvent) event).getPlayer());
        private final PluginManager manager;
        private final Server audienceServer;
        // The returned capability never hands out a raw recipient or an iterable.
        private final net.kyori.adventure.audience.Audience messages = new net.kyori.adventure.audience.Audience() {
            @Override public void sendMessage(net.kyori.adventure.text.Component message) {
                requireOpen();
                net.kyori.adventure.audience.Audience.audience(List.copyOf(viewers)).sendMessage(message);
            }
        };
        private RegisteredListener onJoin;
        private RegisteredListener onQuit;
        private boolean open;
        private boolean retired;

        AudienceScope(Scope host) {
            this.host = host;
            manager = (PluginManager) Proxy.newProxyInstance(PluginManager.class.getClassLoader(),
                new Class<?>[] {PluginManager.class}, (self, method, args) -> {
                    requireOpen();
                    if (!method.equals(PluginManager.class.getMethod("registerEvent", Class.class,
                            Listener.class, EventPriority.class, org.bukkit.plugin.EventExecutor.class,
                            Plugin.class, boolean.class)))
                        throw unsupported(method.getName());
                    if (args[1] != listener || args[4] != host.owner || !Boolean.TRUE.equals(args[5]))
                        throw new IllegalArgumentException("Invalid direct listener identity");
                    if (args[0] == org.bukkit.event.player.PlayerJoinEvent.class && args[2] == EventPriority.LOWEST &&
                            args[3] == join && onJoin == null) {
                        onJoin = register(org.bukkit.event.player.PlayerJoinEvent.class,
                            org.bukkit.event.player.PlayerJoinEvent.getHandlerList(), EventPriority.LOWEST, join);
                    } else if (args[0] == org.bukkit.event.player.PlayerQuitEvent.class &&
                            args[2] == EventPriority.MONITOR && args[3] == quit && onQuit == null) {
                        onQuit = register(org.bukkit.event.player.PlayerQuitEvent.class,
                            org.bukkit.event.player.PlayerQuitEvent.getHandlerList(), EventPriority.MONITOR, quit);
                    } else {
                        throw new IllegalArgumentException("Unexpected viewer event signature");
                    }
                    return null;
                });
            audienceServer = seal(Server.class, name -> {
                requireOpen();
                return switch (name) {
                    case "getConsoleSender" -> host.console;
                    case "getOnlinePlayers" -> List.<org.bukkit.entity.Player>of();
                    case "getPluginManager" -> manager;
                    default -> throw unsupported(name);
                };
            });
        }

        private RegisteredListener register(Class<? extends Event> type, HandlerList list,
                EventPriority priority, org.bukkit.plugin.EventExecutor executor) {
            var slot = new RegisteredListener(listener, (who, event) -> {
                requireOpen();
                if (who != listener || event.getClass() != type || event.isAsynchronous())
                    throw new IllegalArgumentException("Unexpected viewer event");
                executor.execute(who, event);
            }, priority, host.owner, true);
            list.register(slot);
            return slot;
        }

        private void requireOpen() {
            host.requireHost();
            if (!open || host.phase != Phase.STARTED) throw new IllegalStateException("Audience not open");
        }

        // Simulates the audited direct Bukkit ABI calls; failSecond is an owned rollback witness.
        void open(boolean failSecond) {
            host.requireHost();
            if (open || retired || host.phase != Phase.STARTED) throw new IllegalStateException("Audience phase mismatch");
            open = true;
            try {
                requires(audienceServer.getConsoleSender() == host.console);
                requires(audienceServer.getOnlinePlayers().isEmpty());
                var plugins = audienceServer.getPluginManager();
                plugins.registerEvent(org.bukkit.event.player.PlayerJoinEvent.class,
                    listener, EventPriority.LOWEST, join, host.owner, true);
                plugins.registerEvent(org.bukkit.event.player.PlayerQuitEvent.class,
                    listener, failSecond ? EventPriority.HIGHEST : EventPriority.MONITOR, quit, host.owner, true);
            } catch (RuntimeException | Error failure) {
                close();
                throw failure;
            }
        }

        void close() {
            host.requireHost();
            open = false;
            retired = true;
            HandlerList.unregisterAll(listener);
            onJoin = null;
            onQuit = null;
            viewers.clear();
        }
    }

    private static void audienceListeners(Scope scope) throws EventException {
        var failedAudience = new AudienceScope(scope);
        try {
            failedAudience.open(true);
            throw new AssertionError("Wrong listener priority admitted");
        } catch (IllegalArgumentException expected) { }
        requires(failedAudience.retired && HandlerList.getRegisteredListeners(scope.owner).isEmpty());
        try {
            failedAudience.open(false);
            throw new AssertionError("Retired audience resurrected");
        } catch (IllegalStateException expected) { }

        var audience = new AudienceScope(scope);
        audience.open(false);
        var joinSlot = audience.onJoin;
        var quitSlot = audience.onQuit;
        requires(joinSlot.getPriority() == EventPriority.LOWEST && quitSlot.getPriority() == EventPriority.MONITOR &&
            joinSlot.isIgnoringCancelled() && quitSlot.isIgnoringCancelled());
        try {
            audience.manager.registerEvent(org.bukkit.event.player.PlayerJoinEvent.class, audience.listener,
                EventPriority.LOWEST, audience.join, new Identity("OwnedFixture"), true);
            throw new AssertionError("Same-name foreign owner admitted");
        } catch (IllegalArgumentException expected) { }
        var received = new ArrayList<net.kyori.adventure.text.Component>();
        var viewer = (org.bukkit.entity.Player) Proxy.newProxyInstance(
            org.bukkit.entity.Player.class.getClassLoader(), new Class<?>[] {org.bukkit.entity.Player.class},
            (self, method, args) -> {
                if (method.getName().equals("sendMessage") && method.getParameterCount() == 1 &&
                        method.getParameterTypes()[0] == net.kyori.adventure.text.Component.class) {
                    received.add((net.kyori.adventure.text.Component) args[0]);
                    return null;
                }
                throw unsupported(method.getName());
            });
        var retainedMessages = audience.messages;
        var marker = net.kyori.adventure.text.Component.text("owned audience fixture");
        retainedMessages.sendMessage(marker);
        requires(received.isEmpty());
        var joined = new org.bukkit.event.player.PlayerJoinEvent(viewer, (net.kyori.adventure.text.Component) null);
        var departed = new org.bukkit.event.player.PlayerQuitEvent(viewer, (net.kyori.adventure.text.Component) null,
            org.bukkit.event.player.PlayerQuitEvent.QuitReason.DISCONNECTED);
        try {
            joinSlot.callEvent(departed);
            throw new AssertionError("Event type confused");
        } catch (IllegalArgumentException expected) { }
        joinSlot.callEvent(joined);
        requires(audience.viewers.size() == 1 && audience.viewers.contains(viewer));
        retainedMessages.sendMessage(marker);
        requires(received.size() == 1 && received.get(0) == marker);
        quitSlot.callEvent(departed);
        retainedMessages.sendMessage(marker);
        requires(audience.viewers.isEmpty() && received.size() == 1);
        joinSlot.callEvent(joined);
        audience.close();
        requires(audience.viewers.isEmpty() && HandlerList.getRegisteredListeners(scope.owner).isEmpty());
        try {
            joinSlot.callEvent(joined);
            throw new AssertionError("Retained closed audience listener ran");
        } catch (IllegalStateException expected) { }
        try {
            audience.audienceServer.getOnlinePlayers();
            throw new AssertionError("Closed audience could read online viewers");
        } catch (IllegalStateException expected) { }
        try {
            retainedMessages.sendMessage(marker);
            throw new AssertionError("Closed audience forwarded a message");
        } catch (IllegalStateException expected) { }
        requires(received.size() == 1);
        System.out.println("PASS: genuine Adventure component forwarding to one owned viewer; quit and close revoke delivery.");
        System.out.println("PASS: genuine Paper direct audience listener ABI, owned viewer cleanup and rollback.");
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
        expansionEvents(scope);
        audienceListeners(scope);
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
