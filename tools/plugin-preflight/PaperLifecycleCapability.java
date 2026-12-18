// Startup-only Paper 1.21.11 ABI slice. No global Bukkit installation or plugin loading.
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.lang.reflect.Modifier;
import java.util.Objects;
import java.util.function.BooleanSupplier;

public final class PaperLifecycleCapability implements AutoCloseable {
    private final Thread hostThread = Thread.currentThread();
    private final Class<?> plugin;
    private final Class<?> configuredLoader;
    private final Class<?> lifecycleManager;
    private final Method createLifecycle;
    private final Method getPlugin;
    private final Method getGroup;
    private final Object unsafe;

    private ClassLoader awaiting;
    private Object claimed;
    private boolean closed;

    public PaperLifecycleCapability(ClassLoader trustedApi) throws ReflectiveOperationException {
        Objects.requireNonNull(trustedApi);
        var unsafeApi = type("org.bukkit.UnsafeValues", trustedApi);
        plugin = type("org.bukkit.plugin.java.JavaPlugin", trustedApi);
        configuredLoader = type("io.papermc.paper.plugin.provider.classloader.ConfiguredPluginClassLoader", trustedApi);
        var group = type("io.papermc.paper.plugin.provider.classloader.PluginClassLoaderGroup", trustedApi);
        var meta = type("io.papermc.paper.plugin.configuration.PluginMeta", trustedApi);
        lifecycleManager = type("io.papermc.paper.plugin.lifecycle.event.LifecycleEventManager", trustedApi);
        if (!unsafeApi.isInterface() || !configuredLoader.isInterface() || !lifecycleManager.isInterface())
            throw new IllegalArgumentException("unexpected trusted Paper startup type");
        createLifecycle = exact(unsafeApi, "createPluginLifecycleEventManager", lifecycleManager,
            plugin, BooleanSupplier.class);
        getPlugin = exact(configuredLoader, "getPlugin", plugin);
        getGroup = exact(configuredLoader, "getGroup", group);
        exact(configuredLoader, "getConfiguration", meta);
        exact(configuredLoader, "init", void.class, plugin);
        exact(configuredLoader, "loadClass", Class.class, String.class, boolean.class, boolean.class, boolean.class);
        unsafe = Proxy.newProxyInstance(trustedApi, new Class<?>[] {unsafeApi}, this::callUnsafe);
    }

    private static Class<?> type(String name, ClassLoader host) throws ClassNotFoundException {
        var type = Class.forName(name, false, host);
        if (type.getClassLoader() != host) throw new IllegalArgumentException("foreign Paper startup ABI");
        return type;
    }

    private static Method exact(Class<?> type, String name, Class<?> returns, Class<?>... args)
            throws ReflectiveOperationException {
        var method = type.getMethod(name, args);
        if (method.getReturnType() != returns || Modifier.isStatic(method.getModifiers()))
            throw new NoSuchMethodException("Paper startup ABI mismatch " + name);
        return method;
    }

    private void requireHostThread() {
        if (Thread.currentThread() != hostThread) throw new IllegalStateException("foreign Paper startup thread");
    }

    /** For the trusted Server.getUnsafe route; all other UnsafeValues methods fail closed. */
    public Object unsafeValues() { return unsafe; }

    /** Called by the host just before invoking the admitted JavaPlugin constructor. */
    public void begin(ClassLoader owner) throws ReflectiveOperationException {
        requireHostThread();
        if (closed || awaiting != null || !configuredLoader.isInstance(owner) ||
            owner == plugin.getClassLoader() || getPlugin.invoke(owner) != null || getGroup.invoke(owner) != null)
            throw new IllegalArgumentException("expected one fresh, owned, isolated configured loader");
        awaiting = owner;
    }

    private Object callUnsafe(Object proxy, Method method, Object[] args) {
        if (method.getDeclaringClass() == Object.class) return objectMethod(proxy, method, args);
        if (!method.equals(createLifecycle)) throw new UnsupportedOperationException("Paper unsafe method not admitted");
        requireHostThread();
        if (closed || awaiting == null || claimed != null || !plugin.isInstance(args[0]) ||
            args[0].getClass().getClassLoader() != awaiting ||
            Thread.currentThread().getContextClassLoader() != awaiting ||
            !(args[1] instanceof BooleanSupplier))
            throw new IllegalStateException("Paper lifecycle creation outside the admitted constructor");
        var manager = Proxy.newProxyInstance(lifecycleManager.getClassLoader(), new Class<?>[] {lifecycleManager},
            (self, operation, parameters) -> {
                if (operation.getDeclaringClass() == Object.class) return objectMethod(self, operation, parameters);
                // STARTUP Vault uses Bukkit event registration, not Paper lifecycle event registration.
                // This slice does not accept or silently retain any Paper lifecycle handler.
                throw new UnsupportedOperationException("Paper lifecycle event registration is unavailable");
            });
        claimed = args[0];
        return manager;
    }

    private static Object objectMethod(Object object, Method method, Object[] args) {
        return switch (method.getName()) {
            case "toString" -> "MoreCore Paper constructor capability";
            case "hashCode" -> System.identityHashCode(object);
            case "equals" -> object == args[0];
            default -> throw new UnsupportedOperationException("unsupported object operation");
        };
    }

    /** Close the grant after constructor return, proving the configured loader recorded the exact instance. */
    public void seal(Object instance) throws ReflectiveOperationException {
        requireHostThread();
        try {
            if (closed || instance == null || awaiting == null || claimed != instance ||
                getPlugin.invoke(awaiting) != instance)
                throw new IllegalStateException("Paper configured loader did not bind the constructed instance");
        } finally {
            close();
        }
    }

    @Override public void close() {
        requireHostThread();
        closed = true;
        claimed = null;
        awaiting = null;
    }
}
