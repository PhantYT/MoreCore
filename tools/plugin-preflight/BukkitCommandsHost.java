// Clean-room, bounded admission of exact Bukkit PluginCommand objects from a trusted API.
// No command-map replacement or third-party archive loading is performed here.
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;

public final class BukkitCommandsHost {
    private static final int CAP = 64;
    public record Declaration(String label, String permission, boolean exposed) {}
    public enum Result { UNKNOWN, DENIED, HANDLED, UNHANDLED }
    private record Entry(Object command, Object owner, Declaration declaration) {}

    private final Thread hostThread = Thread.currentThread();
    private final Class<?> plugin;
    private final Class<?> sender;
    private final Constructor<?> constructor;
    private final Method getPlugin;
    private final Method setPermission;
    private final Method hasPermission;
    private final Method execute;
    private final Map<String, Entry> commands = new HashMap<>();
    private final IdentityHashMap<Object, Boolean> owners = new IdentityHashMap<>();

    public BukkitCommandsHost(ClassLoader trustedApi) throws ReflectiveOperationException {
        Objects.requireNonNull(trustedApi);
        plugin = exactClass("org.bukkit.plugin.Plugin", trustedApi);
        sender = exactClass("org.bukkit.command.CommandSender", trustedApi);
        var command = exactClass("org.bukkit.command.PluginCommand", trustedApi);
        if (!plugin.isInterface() || !sender.isInterface())
            throw new IllegalArgumentException("unexpected trusted Bukkit command ABI identities");
        constructor = command.getDeclaredConstructor(String.class, plugin);
        if (!constructor.trySetAccessible()) throw new IllegalAccessException("PluginCommand constructor not accessible");
        getPlugin = exact(command, "getPlugin", plugin);
        setPermission = exact(command, "setPermission", void.class, String.class);
        hasPermission = exact(sender, "hasPermission", boolean.class, String.class);
        execute = exact(command, "execute", boolean.class, sender, String.class, String[].class);
    }

    private static Class<?> exactClass(String name, ClassLoader host) throws ClassNotFoundException {
        var type = Class.forName(name, false, host);
        if (type.getClassLoader() != host) throw new IllegalArgumentException("foreign Bukkit API identity");
        return type;
    }

    private static Method exact(Class<?> type, String name, Class<?> returns, Class<?>... args)
            throws ReflectiveOperationException {
        var method = type.getMethod(name, args);
        if (method.getReturnType() != returns) throw new NoSuchMethodException("Bukkit command ABI mismatch " + name);
        return method;
    }

    private void requireHostThread() {
        if (Thread.currentThread() != hostThread) throw new IllegalStateException("foreign Bukkit command thread");
    }

    private static boolean validLabel(String label) {
        return label != null && label.length() <= 32 && label.matches("[a-z][a-z0-9_-]*");
    }

    /** Create exact owner-bound objects atomically; none become dispatchable before publish. */
    public void stage(Object owner, List<Declaration> declarations) throws ReflectiveOperationException {
        requireHostThread();
        if (!plugin.isInstance(owner) || owners.containsKey(owner) || declarations.isEmpty() ||
            declarations.size() > CAP - commands.size() || owners.size() >= CAP)
            throw new IllegalArgumentException("invalid Bukkit command owner or declaration count");
        var labels = new java.util.HashSet<String>();
        var pending = new ArrayList<Entry>();
        for (var declaration : declarations) {
            var label = declaration.label;
            var permission = declaration.permission;
            if (!validLabel(label) || commands.containsKey(label) || !labels.add(label) ||
                permission == null || permission.length() > 96 || !permission.matches("[a-z][a-z0-9_.-]*"))
                throw new IllegalArgumentException("invalid or duplicate Bukkit declaration");
            var command = constructor.newInstance(label, owner);
            if (getPlugin.invoke(command) != owner) throw new IllegalArgumentException("foreign Bukkit command owner");
            setPermission.invoke(command, permission);
            pending.add(new Entry(command, owner, declaration));
        }
        pending.forEach(entry -> commands.put(entry.declaration.label, entry));
        owners.put(owner, Boolean.FALSE);
    }

    /** Narrow lookup seam for JavaPlugin.getCommand, including onEnable. */
    public Object forOwner(Object owner, String label) {
        requireHostThread();
        var entry = commands.get(label);
        return entry != null && entry.owner == owner && owners.containsKey(owner) &&
            Thread.currentThread().getContextClassLoader() == owner.getClass().getClassLoader()
            ? entry.command : null;
    }

    public void publish(Object owner) {
        requireHostThread();
        if (owners.get(owner) != Boolean.FALSE) throw new IllegalStateException("no staged Bukkit owner");
        owners.put(owner, Boolean.TRUE);
    }

    /** The server route controls permission and exposure even if a plugin mutates its command object. */
    public Result dispatch(Object source, String label, String[] arguments) throws ReflectiveOperationException {
        requireHostThread();
        Objects.requireNonNull(arguments);
        if (!validLabel(label)) return Result.UNKNOWN;
        if (!sender.isInstance(source) || arguments.length > 16)
            throw new IllegalArgumentException("invalid Bukkit sender or argument count");
        var safeArgs = arguments.clone();
        for (var arg : safeArgs) {
            if (arg == null || arg.length() > 128 || arg.chars().anyMatch(Character::isISOControl))
                throw new IllegalArgumentException("invalid Bukkit command argument");
        }
        var entry = commands.get(label);
        if (entry == null || !entry.declaration.exposed || owners.get(entry.owner) != Boolean.TRUE)
            return Result.UNKNOWN;
        var thread = Thread.currentThread();
        var host = thread.getContextClassLoader();
        boolean permitted;
        try {
            permitted = Boolean.TRUE.equals(hasPermission.invoke(source, entry.declaration.permission));
        } finally {
            // Resolve permission in the caller's context without retaining
            // any loader changes made by the permission implementation.
            thread.setContextClassLoader(host);
        }
        // Permission resolution is a Java callback and may synchronously retire this
        // route. Never execute a retired command or substitute a new registration.
        if (commands.get(label) != entry || owners.get(entry.owner) != Boolean.TRUE)
            return Result.UNKNOWN;
        if (!permitted) return Result.DENIED;
        thread.setContextClassLoader(entry.owner.getClass().getClassLoader());
        try {
            return Boolean.TRUE.equals(execute.invoke(entry.command, source, label, safeArgs))
                ? Result.HANDLED : Result.UNHANDLED;
        } finally {
            thread.setContextClassLoader(host);
        }
    }

    /** Removes server visibility and dispatch; does not revoke plugin-held raw Java references. */
    public void retire(Object owner) {
        requireHostThread();
        if (owners.remove(owner) != null) commands.values().removeIf(entry -> entry.owner == owner);
    }
}
