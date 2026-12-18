// Startup probe only: two MONITOR event handlers, one named permission; no player permission mutation.
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Modifier;
import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import org.bukkit.event.EventException;
import org.bukkit.event.EventHandler;
import org.bukkit.event.EventPriority;
import org.bukkit.event.HandlerList;
import org.bukkit.event.Listener;
import org.bukkit.event.player.PlayerJoinEvent;
import org.bukkit.event.server.PluginEnableEvent;
import org.bukkit.permissions.Permission;
import org.bukkit.permissions.PermissionDefault;
import org.bukkit.plugin.PluginManager;
import org.bukkit.plugin.RegisteredListener;
import org.bukkit.plugin.java.JavaPlugin;

final class PaperOwnedPluginManager {
    private static final String NAME = "vault.update";
    private record Registration(HandlerList list, RegisteredListener listener) {}
    private final Thread host = Thread.currentThread();
    private final JavaPlugin owner;
    private final ClassLoader ownerLoader;
    private final PluginManager manager;
    private List<Registration> registrations = List.of();
    private Permission permission;
    private boolean closed;

    PaperOwnedPluginManager(JavaPlugin owner) {
        this.owner = owner;
        ownerLoader = owner.getClass().getClassLoader();
        manager = (PluginManager) Proxy.newProxyInstance(PluginManager.class.getClassLoader(),
            new Class<?>[] {PluginManager.class}, (proxy, method, args) -> {
                requireScope();
                if (!owner.isEnabled()) throw new IllegalStateException("Plugin not enabled");
                return switch (method.getName()) {
                    case "registerEvents" -> {
                        if (args[1] != owner || !(args[0] instanceof Listener supplied))
                            throw new IllegalArgumentException("Invalid listener owner");
                        register(supplied);
                        yield null;
                    }
                    case "getPermission" -> NAME.equals(args[0]) ? permission : null;
                    case "addPermission" -> {
                        var candidate = admittedPermission(args[0]);
                        if (permission != null) throw new IllegalArgumentException("Duplicate permission");
                        permission = candidate;
                        yield null;
                    }
                    // Permission constructors/setDefault call these real Bukkit hooks. This scope has no subscribers.
                    case "getPermissionSubscriptions" -> {
                        if (!NAME.equals(args[0])) throw new IllegalArgumentException("Permission not admitted");
                        yield Set.of();
                    }
                    case "recalculatePermissionDefaults" -> {
                        admittedPermission(args[0]);
                        if (permission != null && permission != args[0])
                            throw new IllegalArgumentException("Permission identity differs");
                        yield null;
                    }
                    default -> throw new UnsupportedOperationException("Unsupported PluginManager method: " + method.getName());
                };
            });
    }

    private Permission admittedPermission(Object object) {
        if (object == null || object.getClass() != Permission.class)
            throw new IllegalArgumentException("Foreign permission");
        var supplied = (Permission) object;
        if (!NAME.equals(supplied.getName()) || !supplied.getChildren().isEmpty() ||
                supplied.getDefault() != PermissionDefault.OP)
            throw new IllegalArgumentException("Permission shape not admitted");
        return supplied;
    }

    private void requireScope() {
        if (closed || Thread.currentThread() != host || host.getContextClassLoader() != ownerLoader)
            throw new IllegalStateException("Foreign or retired PluginManager scope");
    }

    private void register(Listener supplied) {
        var type = supplied.getClass();
        if (!registrations.isEmpty() || type.getClassLoader() != ownerLoader || !Modifier.isPublic(type.getModifiers()))
            throw new IllegalArgumentException("Foreign or duplicate listener");
        var pending = new ArrayList<Registration>();
        var seen = new HashSet<Class<?>>();
        for (var method : type.getDeclaredMethods()) {
            var handler = method.getAnnotation(EventHandler.class);
            if (handler == null) continue;
            var parameters = method.getParameterTypes();
            if (!Modifier.isPublic(method.getModifiers()) || Modifier.isStatic(method.getModifiers()) ||
                    method.getReturnType() != void.class || parameters.length != 1 || !seen.add(parameters[0]) ||
                    handler.priority() != EventPriority.MONITOR || handler.ignoreCancelled())
                throw new IllegalArgumentException("Invalid or duplicate event method");
            var eventType = parameters[0];
            var list = eventType == PlayerJoinEvent.class ? PlayerJoinEvent.getHandlerList() :
                eventType == PluginEnableEvent.class ? PluginEnableEvent.getHandlerList() : null;
            if (list == null) throw new IllegalArgumentException("Event not admitted");
            pending.add(new Registration(list, new RegisteredListener(supplied, (listener, event) -> {
                requireScope();
                if (!owner.isEnabled() || listener != supplied || event.getClass() != eventType || event.isAsynchronous())
                    throw new IllegalArgumentException("Foreign event dispatch");
                try {
                    method.invoke(listener, event);
                } catch (IllegalAccessException | InvocationTargetException failure) {
                    throw new EventException(failure);
                }
            }, EventPriority.MONITOR, owner, false)));
        }
        if (pending.size() != 2) throw new IllegalArgumentException("Missing required event methods");
        int published = 0;
        try {
            for (var entry : pending) {
                entry.list.register(entry.listener);
                published++;
            }
            registrations = List.copyOf(pending);
        } catch (RuntimeException | Error failure) {
            for (int i = 0; i < published; i++) pending.get(i).list.unregister(pending.get(i).listener);
            throw failure;
        }
    }

    PluginManager view() { return manager; }

    void retire() {
        if (Thread.currentThread() != host) throw new IllegalStateException("Foreign retire thread");
        closed = true;
        for (var entry : registrations) entry.list.unregister(entry.listener);
        registrations = List.of();
        permission = null;
    }
}
