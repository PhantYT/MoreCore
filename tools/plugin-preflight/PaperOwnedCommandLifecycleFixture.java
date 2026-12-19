// Local interop probe: genuine Paper manager default method, owned event and registrar.
// Not a live Paper command dispatcher or an implementation of Paper's Commands.
import io.papermc.paper.plugin.configuration.PluginMeta;
import io.papermc.paper.plugin.lifecycle.event.LifecycleEventManager;
import io.papermc.paper.plugin.lifecycle.event.LifecycleEventOwner;
import io.papermc.paper.plugin.lifecycle.event.handler.LifecycleEventHandler;
import io.papermc.paper.plugin.lifecycle.event.handler.configuration.LifecycleEventHandlerConfiguration;
import io.papermc.paper.plugin.lifecycle.event.registrar.Registrar;
import io.papermc.paper.plugin.lifecycle.event.registrar.RegistrarEvent;
import io.papermc.paper.plugin.lifecycle.event.types.LifecycleEventType;
import java.util.ArrayList;
import java.util.List;

public final class PaperOwnedCommandLifecycleFixture {
    record Owner(String name) implements LifecycleEventOwner {
        @Override public PluginMeta getPluginMeta() {
            throw new UnsupportedOperationException("fixture has no plugin metadata");
        }
    }

    static final class CommandSink implements Registrar {
        private final List<String> literals = new ArrayList<>();
        private boolean open = true;
        void register(String literal) {
            require(open, "registrar used after event");
            require(literals.isEmpty(), "more than one registration in event");
            literals.add(literal);
        }
    }

    record CommandEvent(CommandSink registrar) implements RegistrarEvent<CommandSink> {}

    record Config(Owner owner, LifecycleEventHandler<? super CommandEvent> callback)
            implements LifecycleEventHandlerConfiguration<Owner> {}

    record Type(Owner owner) implements LifecycleEventType<Owner, CommandEvent, Config> {
        @Override public String name() { return "fixture_commands"; }
        @Override public Config newHandler(LifecycleEventHandler<? super CommandEvent> callback) {
            return new Config(owner, callback);
        }
    }

    // One callback per owner generation in this fixture. Do not infer this bound for Paper.
    static final class Manager implements LifecycleEventManager<Owner>, AutoCloseable {
        private final Owner owner;
        private Config active;
        private boolean closed;
        Manager(Owner owner) { this.owner = owner; }
        @Override public void registerEventHandler(LifecycleEventHandlerConfiguration<? super Owner> config) {
            require(!closed && config instanceof Config c && c.owner() == owner && active == null,
                "registration outside active owner grant or duplicate");
            active = (Config) config;
        }

        CommandSink fire() {
            var sink = new CommandSink();
            try {
                if (active != null) active.callback().run(new CommandEvent(sink));
                return sink;
            } finally {
                sink.open = false;
            }
        }

        @Override public void close() {
            closed = true;
            active = null;
        }
    }

    static void require(boolean condition, String reason) {
        if (!condition) throw new IllegalStateException(reason);
    }

    static void denied(Runnable action) {
        try {
            action.run();
        } catch (IllegalStateException expected) {
            return;
        }
        throw new AssertionError("expected local fixture denial");
    }

    public static void main(String[] args) {
        var owner = new Owner("fixture");
        var type = new Type(owner);
        var manager = new Manager(owner);
        var stale = type.newHandler(event -> event.registrar().register("old"));
        // Run Paper's actual inherited two-argument default implementation.
        manager.registerEventHandler(type, stale.callback());
        var first = manager.fire();
        require(first.literals.equals(List.of("old")), "default overload did not deliver");
        denied(() -> first.register("late"));
        denied(() -> manager.registerEventHandler(stale));

        manager.close();
        require(manager.fire().literals.isEmpty(), "old callback remained after disable");
        denied(() -> manager.registerEventHandler(type, stale.callback()));

        var next = new Owner("fixture");
        require(owner.equals(next) && owner != next, "test requires same name, new instance");
        try (var fresh = new Manager(next)) {
            denied(() -> fresh.registerEventHandler(stale));
            // Invoke the one-argument configuration overload with a newly owned config.
            fresh.registerEventHandler(new Type(next).newHandler(event -> event.registrar().register("new")));
            require(fresh.fire().literals.equals(List.of("new")), "stale or absent callback after recreate");
        }

        System.out.println("PASS: genuine Paper manager overloads, owned callback delivery and retirement; synthetic registrar.");
    }
}
