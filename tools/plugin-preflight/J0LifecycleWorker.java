// Fixed repository-owned Java callback fixture. Not a Bukkit plugin or a runtime loader.
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.TreeSet;
import java.util.LinkedHashMap;
import java.util.StringJoiner;
import java.util.logging.Handler;
import java.util.logging.Level;
import java.util.logging.LogRecord;
import java.util.logging.Logger;
import java.util.jar.JarEntry;
import java.util.jar.JarInputStream;
import java.util.jar.JarOutputStream;

public final class J0LifecycleWorker {
    private enum State { NEW, READY, LOADED, ENABLING, ENABLED, DISABLED, FAILED_LOAD, STOPPED }
    private enum TransportFixture { NORMAL, HANG_AFTER_READY, OVERSIZED_READY, OVERSIZED_READY_THEN_HANG, STDERR_THEN_HANG, INVALID_ENABLE_WITNESS, EXTRA_AFTER_STOP }
    private State state = State.NEW;
    private static final int LEGACY_TASK = 0;
    private static final int MAX_SCHEDULED = 2;
    private final LinkedHashMap<Integer, ScheduledTask> tasks = new LinkedHashMap<>();

    private static final class ScheduledTask {
        int remaining = 2;
        final int period;
        final boolean fail;

        ScheduledTask(int period, boolean fail) {
            this.period = period;
            this.fail = fail;
        }
    }
    private boolean fixturePresent;
    private int newestSession;
    private int activeSession;
    private final FixtureHooks hooks = new FixtureHooks();

    private static final class FixtureCallbackFailure extends RuntimeException {
        private static final long serialVersionUID = 1L;
    }

    private static final class FixtureLog extends Handler {
        int infos, warnings;

        @Override public void publish(LogRecord record) {
            if (record.getLevel() == Level.INFO && record.getMessage().equals("fixture ready")) ++infos;
            else if (record.getLevel() == Level.WARNING && record.getMessage().equals("fixture warning")) ++warnings;
            else throw new IllegalStateException("unexpected owned log record");
        }

        @Override public void flush() {}
        @Override public void close() {}
    }

    private static final class FixtureChatEvent {
        private boolean cancelled;
    }

    private static final class FixtureHooks {
        int loaded, enabled, commands, scheduled, disabled;
        int joins, chats, quits;
        int chatObserved, chatDelivered;
        private final TreeSet<String> registered = new TreeSet<>();
        private final FixtureLog log = new FixtureLog();
        // Private logger, not a process/global log sink or an extension point.
        private final Logger logger = new Logger("morecore-owned-fixture", null) {};

        FixtureHooks() {
            logger.setUseParentHandlers(false);
            logger.setLevel(Level.ALL);
            logger.addHandler(log);
        }

        void onLog(boolean warning) {
            if (warning) logger.warning("fixture warning");
            else logger.info("fixture ready");
        }

        String logTrace() { return "OK LOGTRACE " + log.infos + " " + log.warnings; }
        void onLoad(boolean fail) {
            ++loaded;
            if (fail) throw new FixtureCallbackFailure();
        }
        void onEnable(boolean fail, boolean aliases) {
            ++enabled;
            if (!registered.add("ping")) throw new IllegalStateException("duplicate owned registration");
            if (aliases && !registered.add("peek")) throw new IllegalStateException("duplicate owned alias");
            if (fail) throw new FixtureCallbackFailure();
        }
        String onCommand(String label) {
            if (!registered.contains(label)) return "ERR COMMAND";
            // Both labels resolve the same fixed plugin callback. Neither is
            // dispatched through a server console or an external command map.
            ++commands;
            return "OK COMMAND pong";
        }
        String onComplete(String prefix) {
            // Fixed fixture registry; no console command or external registration.
            return registered.stream().filter(name -> name.startsWith(prefix))
                .map(name -> " " + name).reduce("", String::concat);
        }
        String commandRegistration() {
            return registered.isEmpty() ? "OK REGISTERED" : "OK REGISTERED " + String.join(" ", registered);
        }
        void revokeCommands() { registered.clear(); }
        void onFailedCommand() { throw new FixtureCallbackFailure(); }
        void onScheduledCallback(boolean fail) {
            ++scheduled;
            if (fail) throw new FixtureCallbackFailure();
        }
        void onDisable(boolean fail) {
            ++disabled;
            if (fail) throw new FixtureCallbackFailure();
        }
        void onJoin() { ++joins; }
        void onChat(boolean fail) {
            ++chats;
            if (fail) throw new FixtureCallbackFailure();
        }
        String onCancelableChat(boolean cancel) {
            var event = new FixtureChatEvent();
            if (cancel) event.cancelled = true;
            // A fixed monitor observes either outcome; the downstream side effect is
            // admitted only after the cancelable callback has finished.
            ++chatObserved;
            if (event.cancelled) return "OK CHAT cancelled";
            ++chatDelivered;
            return "OK CHAT delivered";
        }
        enum Priority { LOW, NORMAL, HIGH, MONITOR }
        record ChatListener(Priority priority, boolean ignoreCancelled,
                            java.util.function.Consumer<FixtureChatEvent> callback) {}

        String onPriorityChat(boolean cancel, boolean restore) {
            var event = new FixtureChatEvent();
            var trace = new StringJoiner(",");
            // Deliberately register in reverse order. Monitoring observes
            // the final state regardless of cancellation and never writes it.
            var listeners = java.util.List.of(
                new ChatListener(Priority.MONITOR, false,
                    e -> trace.add(e.cancelled ? "monitor-cancelled" : "monitor-delivered")),
                new ChatListener(Priority.HIGH, false, e -> {
                    trace.add("high");
                    if (restore) e.cancelled = false;
                }),
                new ChatListener(Priority.NORMAL, true, e -> trace.add("normal")),
                new ChatListener(Priority.LOW, false, e -> {
                    trace.add("low");
                    if (cancel) e.cancelled = true;
                })
            );
            listeners.stream().sorted(java.util.Comparator.comparing(ChatListener::priority)).forEach(listener -> {
                if (!event.cancelled || !listener.ignoreCancelled()) listener.callback().accept(event);
            });
            ++chatObserved;
            if (!event.cancelled) ++chatDelivered;
            return "OK CHAT ORDER " + trace;
        }
        String chatTrace() { return "OK CHATTRACE " + chatObserved + " " + chatDelivered; }
        void onQuit() { ++quits; }
        String eventTrace() { return "OK EVENTS " + joins + " " + chats + " " + quits; }
        String trace() {
            return "OK TRACE " + loaded + " " + enabled + " " + commands + " " + scheduled + " " + disabled;
        }
    }

    private String dispatch(String command) {
        return switch (command) {
            case "HELLO J0-1" -> {
                if (state != State.NEW) yield "ERR STATE";
                state = State.READY;
                yield "OK READY";
            }
            case "LOAD", "LOAD fail" -> {
                if (state != State.READY) yield "ERR STATE";
                hooks.onLoad(command.equals("LOAD fail"));
                state = State.LOADED;
                yield "OK LOAD";
            }
            case "ENABLE", "ENABLE fail", "ENABLE aliases", "ENABLE aliases-fail" -> {
                if (state != State.LOADED) yield "ERR STATE";
                state = State.ENABLING;
                hooks.onEnable(command.endsWith("fail"), command.startsWith("ENABLE aliases"));
                state = State.ENABLED;
                yield "OK ENABLE";
            }
            case "COMMAND ping", "COMMAND peek" -> {
                if (state != State.ENABLED) yield "ERR STATE";
                yield hooks.onCommand(command.substring("COMMAND ".length()));
            }
            case "COMPLETE", "COMPLETE p", "COMPLETE pi", "COMPLETE x" -> {
                if (state != State.ENABLED) yield "ERR STATE";
                String prefix = command.length() == 8 ? "" : command.substring(9);
                yield "OK COMPLETE" + hooks.onComplete(prefix);
            }
            case "REGISTERED" -> {
                if (state == State.NEW || state == State.STOPPED) yield "ERR STATE";
                yield hooks.commandRegistration();
            }
            case "COMMAND fail" -> {
                if (state != State.ENABLED) yield "ERR STATE";
                hooks.onFailedCommand();
                yield "OK UNEXPECTED";
            }
            // Closed generation-bound routes for the owned reconnect fixture.
            case "SESSION join 1", "SESSION join 2",
                 "SESSION chat 1", "SESSION chat 2",
                 "SESSION quit 1", "SESSION quit 2" -> {
                if (state != State.ENABLED || fixturePresent) yield "ERR STATE";
                int generation = command.charAt(command.length() - 1) - '0';
                String event = command.substring("SESSION ".length(), command.length() - 2);
                if (event.equals("join")) {
                    if (activeSession != 0 || generation != newestSession + 1) yield "ERR SESSION";
                    newestSession = generation;
                    activeSession = generation;
                    hooks.onJoin();
                } else {
                    if (generation != activeSession) yield "ERR SESSION";
                    if (event.equals("quit")) {
                        activeSession = 0;
                        hooks.onQuit();
                    } else {
                        hooks.onChat(false);
                    }
                }
                yield "OK SESSION " + event + " " + generation;
            }
            // One in-memory fixture participant, never a connection or real player.
            case "EVENT join" -> {
                if (state != State.ENABLED || fixturePresent || activeSession != 0) yield "ERR STATE";
                fixturePresent = true;
                hooks.onJoin();
                yield "OK EVENT join";
            }
            case "EVENT chat", "EVENT chat-fail" -> {
                if (state != State.ENABLED || !fixturePresent) yield "ERR STATE";
                hooks.onChat(command.equals("EVENT chat-fail"));
                yield "OK EVENT chat";
            }
            case "CHAT allow", "CHAT cancel" -> {
                if (state != State.ENABLED || !fixturePresent) yield "ERR STATE";
                yield hooks.onCancelableChat(command.equals("CHAT cancel"));
            }
            // A cancellation decision is scoped to the currently admitted owned session,
            // not the legacy fixture participant or a previous connection generation.
            case "SESSION decide-chat 1 allow", "SESSION decide-chat 1 cancel",
                 "SESSION decide-chat 2 allow", "SESSION decide-chat 2 cancel" -> {
                if (state != State.ENABLED || fixturePresent) yield "ERR STATE";
                int generation = command.charAt("SESSION decide-chat ".length()) - '0';
                if (generation != activeSession) yield "ERR SESSION";
                boolean cancel = command.endsWith("cancel");
                String decision = hooks.onCancelableChat(cancel);
                yield "OK SESSION CHAT " + generation + " " + decision.substring("OK CHAT ".length());
            }
            case "CHAT ORDER allow", "CHAT ORDER cancel", "CHAT ORDER restore" -> {
                if (state != State.ENABLED || !fixturePresent) yield "ERR STATE";
                yield hooks.onPriorityChat(!command.endsWith("allow"), command.endsWith("restore"));
            }
            case "CHATTRACE" -> {
                if (state == State.NEW || state == State.STOPPED) yield "ERR STATE";
                yield hooks.chatTrace();
            }
            // Test-only fixed placement decisions; the JVM cannot touch a chunk.
            // Closed handoff fixture: no general BlockData codec or arbitrary opcode.
            case "BLOCKDATA unavailable", "BLOCKDATA exhausted",
                 "BLOCKDATA minecraft:oak_log[axis=x]", "BLOCKDATA minecraft:air" -> {
                if (state != State.ENABLED || !fixturePresent) yield "ERR STATE";
                yield "OK CONSUMED " + command.substring("BLOCKDATA ".length());
            }
            case "BLOCKPLACE 41 allow", "BLOCKPLACE 42 cancel", "BLOCKPLACE 43 allow" -> {
                if (state != State.ENABLED || !fixturePresent) yield "ERR STATE";
                String tag = command.substring("BLOCKPLACE ".length(), "BLOCKPLACE ".length() + 2);
                yield "OK BLOCKPLACE " + tag + (command.endsWith("allow") ? " proceed" : " cancelled");
            }
            case "BLOCKPLACE fail" -> {
                if (state != State.ENABLED || !fixturePresent) yield "ERR STATE";
                throw new FixtureCallbackFailure();
            }
            case "BLOCKPLACE allow", "BLOCKPLACE cancel" -> {
                if (state != State.ENABLED || !fixturePresent) yield "ERR STATE";
                yield command.equals("BLOCKPLACE cancel") ? "OK BLOCKPLACE cancelled" : "OK BLOCKPLACE proceed";
            }
            case "EVENT quit" -> {
                if (state != State.ENABLED || !fixturePresent) yield "ERR STATE";
                fixturePresent = false;
                hooks.onQuit();
                yield "OK EVENT quit";
            }
            case "MESSAGE greet" -> {
                if (state != State.ENABLED || !fixturePresent) yield "ERR STATE";
                yield "OK MESSAGE \u041f\u0440\u0438\u0432\u0435\u0442, \u0438\u0433\u0440\u043e\u043a! \ud83c\udf0d";
            }
            case "EVENTS" -> {
                if (state == State.NEW || state == State.STOPPED) yield "ERR STATE";
                yield hooks.eventTrace();
            }
            case "LOG info", "LOG warning" -> {
                if (state != State.ENABLED) yield "ERR STATE";
                hooks.onLog(command.equals("LOG warning"));
                yield "OK LOG";
            }
            case "LOGTRACE" -> {
                if (state == State.NEW || state == State.STOPPED) yield "ERR STATE";
                yield hooks.logTrace();
            }
            case "SCHEDULE 2", "SCHEDULE repeat", "SCHEDULE repeat-fail" -> {
                if (state != State.ENABLED) yield "ERR STATE";
                yield schedule(LEGACY_TASK, command.equals("SCHEDULE 2") ? 0 : 3,
                    command.equals("SCHEDULE repeat-fail"));
            }
            case "SCHEDULE task 31", "SCHEDULE task 32", "SCHEDULE task 33" -> {
                if (state != State.ENABLED) yield "ERR STATE";
                int id = taskId(command);
                yield schedule(id, id == 31 ? 3 : 0, id == 33);
            }
            case "CANCEL" -> {
                if (state != State.ENABLED) yield "ERR STATE";
                yield cancel(LEGACY_TASK);
            }
            case "CANCEL task 31", "CANCEL task 32", "CANCEL task 33" -> {
                if (state != State.ENABLED) yield "ERR STATE";
                yield cancel(taskId(command));
            }
            case "TICK" -> {
                if (state != State.ENABLED) yield "ERR STATE";
                yield runScheduled();
            }
            case "TICK batch 2", "TICK batch 4" -> {
                if (state != State.ENABLED) yield "ERR STATE";
                yield runScheduledBatch(command.endsWith("2") ? 2 : 4);
            }
            case "DISABLE", "DISABLE fail" -> {
                if (state != State.ENABLED) yield "ERR STATE";
                disable(command.equals("DISABLE fail"));
                yield "OK DISABLE";
            }
            case "TRACE" -> {
                if (state == State.NEW || state == State.STOPPED) yield "ERR STATE";
                yield hooks.trace();
            }
            case "STOP" -> {
                // A successfully loaded fixture may be shut down before enable,
                // e.g. if the caller cancels its staged bootstrap. It was never
                // active, so there is no disable callback to run.
                if (state != State.DISABLED && state != State.READY && state != State.LOADED
                    && state != State.FAILED_LOAD) yield "ERR STATE";
                state = State.STOPPED;
                yield "OK STOP";
            }
            default -> "ERR OPCODE";
        };
    }

    private static int taskId(String command) {
        // Only the three fixed fixture commands above can reach this parser.
        return 30 + command.charAt(command.length() - 1) - '0';
    }

    private String schedule(int id, int period, boolean fail) {
        if (tasks.containsKey(id)) return "ERR PENDING";
        if (tasks.size() == MAX_SCHEDULED) return "ERR CAPACITY";
        tasks.put(id, new ScheduledTask(period, fail));
        return id == LEGACY_TASK ? "OK SCHEDULE" : "OK SCHEDULE " + id;
    }

    private String cancel(int id) {
        if (tasks.remove(id) == null) return "ERR EMPTY";
        return id == LEGACY_TASK ? "OK CANCEL" : "OK CANCEL " + id;
    }

    // Owned, fixed-size scheduler exchange. Preserve every individual tick's
    // outcome, including idle ticks. A thrown callback stops the loop and the
    // existing failure path revokes all remaining tasks.
    private String runScheduledBatch(int count) {
        var ticks = new StringJoiner("|", "OK BATCH ", "");
        for (int tick = 0; tick < count; ++tick) ticks.add(scheduledTickOutcome());
        return ticks.toString();
    }

    private String runScheduled() {
        return "OK TICK " + scheduledTickOutcome();
    }

    private String scheduledTickOutcome() {
        var completed = new StringJoiner(" ");
        var it = tasks.entrySet().iterator();
        while (it.hasNext()) {
            var entry = it.next();
            var task = entry.getValue();
            if (--task.remaining != 0) continue;
            hooks.onScheduledCallback(task.fail);
            int id = entry.getKey();
            completed.add(id == LEGACY_TASK ? "callback" : Integer.toString(id));
            if (task.period == 0) it.remove();
            else task.remaining = task.period;
        }
        return completed.length() == 0 ? "idle" : completed.toString();
    }

    private void disable(boolean fail) {
        tasks.clear();
        fixturePresent = false;
        activeSession = 0;
        // Revoke callback admission before teardown; even a failing teardown
        // does not reactivate this fixture or cause a second disable attempt.
        state = State.DISABLED;
        hooks.revokeCommands();
        hooks.onDisable(fail);
    }

    private static String request() throws IOException {
        var line = new ByteArrayOutputStream(64);
        for (;;) {
            int b = System.in.read();
            if (b < 0) throw new IOException("unexpected EOF");
            if (b == '\n') return line.toString(StandardCharsets.US_ASCII);
            if (b < 0x20 || b > 0x7e || line.size() == 64) throw new IOException("invalid frame");
            line.write(b);
        }
    }

    private int run(TransportFixture transport) throws InterruptedException {
        try {
            for (int frames = 0; frames < 64; ++frames) {
                String command = request();
                String output;
                try {
                    output = dispatch(command);
                } catch (FixtureCallbackFailure ignored) {
                    // These are fixed fixture failures, not arbitrary plugin handling.
                    // A load failure never reached enable. A failing disable
                    // already revoked its admission and must not run again.
                    // An attempted enable can have initialized partial state and
                    // needs cleanup, but never opens callback admission.
                    if (state == State.ENABLED || state == State.ENABLING) disable(false);
                    else if (state == State.READY) state = State.FAILED_LOAD;
                    output = "ERR CALLBACK";
                }
                if ((transport == TransportFixture.OVERSIZED_READY || transport == TransportFixture.OVERSIZED_READY_THEN_HANG)
                    && output.equals("OK READY")) {
                    System.out.writeBytes((output + " ".repeat(256) + "\n").getBytes(StandardCharsets.US_ASCII));
                    System.out.flush();
                    if (transport == TransportFixture.OVERSIZED_READY_THEN_HANG) Thread.sleep(60_000);
                    return 0;
                }
                if (transport == TransportFixture.STDERR_THEN_HANG && output.equals("OK READY")) {
                    System.err.write('!');
                    System.err.flush();
                    Thread.sleep(60_000);
                }
                if (transport == TransportFixture.INVALID_ENABLE_WITNESS && output.equals("OK ENABLE")) {
                    System.out.writeBytes("ERR OWNED ENABLE\n".getBytes(StandardCharsets.US_ASCII));
                    System.out.flush();
                    request(); // Report if the host sent any further framed request.
                    System.err.write('!');
                    System.err.flush();
                    return 2;
                }
                // Protocol bytes must not depend on the JVM's default encoding.
                System.out.writeBytes((output + "\n").getBytes(StandardCharsets.UTF_8));
                System.out.flush();
                // Fixed owned transport control: emit READY, then leave the next request unanswered.
                if (transport == TransportFixture.HANG_AFTER_READY && output.equals("OK READY")) Thread.sleep(60_000);
                if (state == State.STOPPED) {
                    if (transport == TransportFixture.EXTRA_AFTER_STOP) {
                        System.out.writeBytes("OK CHAT delivered\n".getBytes(StandardCharsets.US_ASCII));
                        System.out.flush();
                    }
                    return 0;
                }
            }
        } catch (IOException ignored) {
            // Fixed error status only; never echo input bytes.
        } finally {
            if (state == State.ENABLED || state == State.ENABLING) disable(false);
        }
        return 2;
    }

    /** Compiled by this fixture and defined again only from its fixed in-memory JAR. */
    public static final class FixedOwnedPlacement {
        private static int phase;

        public static void load() {
            if (phase != 0 || FixedOwnedPlacement.class.getClassLoader() == ClassLoader.getSystemClassLoader()) {
                throw new IllegalStateException("owned archive identity not isolated");
            }
            phase = 1;
        }

        public static void enable() {
            if (phase != 1) throw new IllegalStateException("owned archive not loaded");
            phase = 2;
        }

        public static String blockPlace(boolean cancel) {
            if (phase != 2) throw new IllegalStateException("owned archive not enabled");
            return cancel ? "cancelled" : "proceed";
        }

        public static void disable() {
            if (phase != 2) throw new IllegalStateException("owned archive disable out of order");
            phase = 3;
        }
    }

    /** Narrow, repository-owned ABI. These are not Bukkit API definitions. */
    public interface OwnedPermission {
        boolean auditAllowed();
    }

    public interface OwnedContext {
        void registerPermission(OwnedPermission permission);
        boolean auditAllowed();
    }

    private static final class BootstrapContext implements OwnedContext {
        private enum Phase { LOADING, ENABLING, ENABLED, DISABLING, CLOSED }
        private final ClassLoader owner;
        private Phase phase = Phase.LOADING;
        private OwnedPermission permission;

        BootstrapContext(ClassLoader owner) { this.owner = owner; }

        @Override public void registerPermission(OwnedPermission provider) {
            if (phase != Phase.ENABLING || permission != null || provider == null ||
                Thread.currentThread().getContextClassLoader() != owner ||
                provider.getClass().getClassLoader() != owner)
                throw new IllegalStateException("owned registration admission");
            permission = provider;
        }

        boolean hasPermission() { return phase == Phase.ENABLED && permission != null; }

        @Override public boolean auditAllowed() {
            if (!hasPermission() || Thread.currentThread().getContextClassLoader() != owner)
                throw new IllegalStateException("owned provider not available in this scope");
            return permission.auditAllowed();
        }

        void close() {
            permission = null;
            phase = Phase.CLOSED;
        }
    }

    public static final class FixedOwnedBootstrap {
        private final OwnedContext context;
        private int phase;

        public FixedOwnedBootstrap(OwnedContext context) { this.context = context; }

        private void at(int expected) {
            if (phase != expected ||
                Thread.currentThread().getContextClassLoader() != getClass().getClassLoader())
                throw new IllegalStateException("owned bootstrap lifecycle/scope");
        }

        public void onLoad() { at(0); phase = 1; }
        public void onEnable() {
            at(1);
            context.registerPermission(() -> { at(2); return true; });
            phase = 2;
        }
        public String command() { at(2); return context.auditAllowed() ? "pong" : "denied"; }
        public void onDisable() { at(2); phase = 3; }
    }

    private static final class FixedArchiveLoader extends ClassLoader {
        private static final String BOOTSTRAP = "J0LifecycleWorker$FixedOwnedBootstrap";
        private static final byte[] DESCRIPTOR = ("name: OwnedLifecycle\nmain: " + BOOTSTRAP +
            "\nversion: 1\n").getBytes(StandardCharsets.US_ASCII);

        FixedArchiveLoader() { super(ClassLoader.getPlatformClassLoader()); }

        @Override protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            // Share only the two exact API identities, not the worker or its private registry.
            if (name.equals(OwnedContext.class.getName())) return OwnedContext.class;
            if (name.equals(OwnedPermission.class.getName())) return OwnedPermission.class;
            return super.loadClass(name, resolve);
        }

        Class<?> definePlacement() throws IOException {
            return defineFixed("J0LifecycleWorker$FixedOwnedPlacement", false);
        }

        Class<?> defineBootstrap() throws IOException {
            return defineFixed(BOOTSTRAP, true);
        }

        private Class<?> defineFixed(String name, boolean descriptor) throws IOException {
            String entry = name + ".class";
            byte[] compiled;
            try (var source = J0LifecycleWorker.class.getResourceAsStream("/" + entry)) {
                if (source == null) throw new IOException("missing owned class");
                compiled = source.readNBytes(8193);
            }
            if (compiled.length == 0 || compiled.length > 8192) throw new IOException("owned class size");
            var archive = new ByteArrayOutputStream();
            try (var jar = new JarOutputStream(archive)) {
                if (descriptor) {
                    jar.putNextEntry(new JarEntry("plugin.yml"));
                    jar.write(DESCRIPTOR);
                    jar.closeEntry();
                }
                jar.putNextEntry(new JarEntry(entry));
                jar.write(compiled);
                jar.closeEntry();
            }
            try (var jar = new JarInputStream(new ByteArrayInputStream(archive.toByteArray()))) {
                if (descriptor) {
                    var yaml = jar.getNextJarEntry();
                    if (yaml == null || !"plugin.yml".equals(yaml.getName()) ||
                        !java.util.Arrays.equals(DESCRIPTOR, jar.readNBytes(DESCRIPTOR.length + 1)))
                        throw new IOException("owned descriptor refused");
                }
                var member = jar.getNextJarEntry();
                if (member == null || !entry.equals(member.getName())) throw new IOException("owned archive entry");
                byte[] loaded = jar.readNBytes(8193);
                if (loaded.length != compiled.length || jar.getNextJarEntry() != null)
                    throw new IOException("owned archive shape");
                return defineClass(name, loaded, 0, loaded.length);
            }
        }
    }

    private static void exchangeOwnedArchive(String request, String reply) throws IOException {
        if (!request.equals(request())) throw new IOException("owned archive request out of order");
        ownedArchiveReply(reply);
    }

    private static void ownedArchiveReply(String reply) {
        System.out.writeBytes((reply + "\n").getBytes(StandardCharsets.US_ASCII));
        System.out.flush();
    }

    private static int runOwnedArchivePlacement(boolean cancel) {
        try {
            exchangeOwnedArchive("HELLO J0-1", "OK READY");
            if (!request().equals("LOAD")) return 2;
            var loader = new FixedArchiveLoader();
            Class<?> type = loader.definePlacement();
            if (type.getClassLoader() != loader) return 2;
            var load = type.getMethod("load");
            var enable = type.getMethod("enable");
            var decide = type.getMethod("blockPlace", boolean.class);
            var disable = type.getMethod("disable");
            load.invoke(null);
            ownedArchiveReply("OK LOAD");
            if (!request().equals("ENABLE")) return 2;
            enable.invoke(null);
            try {
                ownedArchiveReply("OK ENABLE");
                exchangeOwnedArchive("EVENT join", "OK EVENT join");
                if (!request().equals("BLOCKPLACE 43 allow")) return 2;
                String outcome = (String) decide.invoke(null, cancel);
                ownedArchiveReply("OK BLOCKPLACE 43 " + outcome);
                if (!request().equals("DISABLE")) return 2;
            } finally {
                disable.invoke(null);
            }
            ownedArchiveReply("OK DISABLE");
            exchangeOwnedArchive("STOP", "OK STOP");
            return 0;
        } catch (IOException | ReflectiveOperationException error) {
            return 2;
        }
    }

    private static Object invokeOwnedBootstrap(Object plugin, BootstrapContext context, String method)
            throws ReflectiveOperationException {
        var thread = Thread.currentThread();
        var original = thread.getContextClassLoader();
        thread.setContextClassLoader(plugin.getClass().getClassLoader());
        try {
            return method.equals("check") ? context.auditAllowed() : plugin.getClass().getMethod(method).invoke(plugin);
        } finally {
            thread.setContextClassLoader(original);
        }
    }

    private static int runOwnedArchiveBootstrap() {
        try {
            exchangeOwnedArchive("HELLO J0-1", "OK READY");
            if (!"LOAD".equals(request())) return 2;
            var loader = new FixedArchiveLoader();
            var type = loader.defineBootstrap();
            if (type.getClassLoader() != loader) return 2;
            var context = new BootstrapContext(loader);
            Object plugin = type.getConstructor(OwnedContext.class).newInstance(context);
            try {
                invokeOwnedBootstrap(plugin, context, "onLoad");
                ownedArchiveReply("OK LOAD");
                if (!"ENABLE".equals(request())) return 2;
                context.phase = BootstrapContext.Phase.ENABLING;
                invokeOwnedBootstrap(plugin, context, "onEnable");
                context.phase = BootstrapContext.Phase.ENABLED;
                try {
                    ownedArchiveReply("OK ENABLE");
                    boolean disabling = false;
                    for (String frame; !disabling && (frame = request()) != null;) {
                        switch (frame) {
                            case "REGISTERED" -> ownedArchiveReply("OK REGISTERED ping");
                            case "SERVICE permissions" -> ownedArchiveReply(
                                context.hasPermission() ? "OK SERVICE permissions" : "ERR SERVICE");
                            case "SERVICE permissions check" -> {
                                if (!Boolean.TRUE.equals(invokeOwnedBootstrap(plugin, context, "check"))) return 2;
                                ownedArchiveReply("OK SERVICE permissions allowed");
                            }
                            case "COMMAND ping" -> {
                                if (!"pong".equals(invokeOwnedBootstrap(plugin, context, "command"))) return 2;
                                ownedArchiveReply("OK COMMAND pong");
                            }
                            case "DISABLE" -> disabling = true;
                            default -> ownedArchiveReply("ERR COMMAND");
                        }
                    }
                    if (!disabling) return 2;
                } finally {
                    context.phase = BootstrapContext.Phase.DISABLING;
                    invokeOwnedBootstrap(plugin, context, "onDisable");
                }
            } finally {
                context.close();
            }
            ownedArchiveReply("OK DISABLE");
            for (String frame; (frame = request()) != null;) {
                switch (frame) {
                    case "STOP" -> { ownedArchiveReply("OK STOP"); return 0; }
                    case "REGISTERED" -> ownedArchiveReply("OK REGISTERED");
                    default -> ownedArchiveReply("ERR STATE");
                }
            }
        } catch (IOException | ReflectiveOperationException | IllegalStateException ignored) {
            // Fixed wire only; do not echo callback errors or input bytes.
        }
        return 2;
    }

    public static void main(String[] args) throws InterruptedException {
        if (args.length == 1 && args[0].equals("--fixture-owned-archive-bootstrap")) {
            System.exit(runOwnedArchiveBootstrap());
        }
        if (args.length == 1 && (args[0].equals("--fixture-owned-archive-allow")
                || args[0].equals("--fixture-owned-archive-cancel"))) {
            System.exit(runOwnedArchivePlacement(args[0].endsWith("cancel")));
        }

        // Used only by the trusted transport test to prove deadline cleanup.
        if (args.length == 1 && args[0].equals("--fixture-hang")) {
            Thread.sleep(60_000);
            return;
        }
        var transport = args.length == 0 ? TransportFixture.NORMAL : switch (args[0]) {
            case "--fixture-hang-after-ready" -> TransportFixture.HANG_AFTER_READY;
            case "--fixture-oversized-ready" -> TransportFixture.OVERSIZED_READY;
            case "--fixture-oversized-ready-then-hang" -> TransportFixture.OVERSIZED_READY_THEN_HANG;
            case "--fixture-stderr-then-hang" -> TransportFixture.STDERR_THEN_HANG;
            case "--fixture-invalid-enable-witness" -> TransportFixture.INVALID_ENABLE_WITNESS;
            case "--fixture-extra-after-stop" -> TransportFixture.EXTRA_AFTER_STOP;
            default -> null;
        };
        if (args.length > 1 || transport == null) System.exit(2);
        System.exit(new J0LifecycleWorker().run(transport));
    }
}
