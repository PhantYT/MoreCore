// Clean-room, explicit subset of the public Bukkit ServicesManager ABI.
// The API ClassLoader is supplied by the verified host, never by plugin bytecode.
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Comparator;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Objects;

public final class BukkitServicesHost {
    private static final int CAP = 64;
    private static final List<String> PRIORITIES = List.of("Lowest", "Low", "Normal", "High", "Highest");
    private record Entry(Class<?> type, Object provider, Object owner, int priority, Object witness) {}

    private final Thread hostThread = Thread.currentThread();
    private final Class<?> manager;
    private final Class<?> plugin;
    private final Class<?> priority;
    private final Constructor<?> witness;
    private final Method register;
    private final Method unregisterAll;
    private final Method unregisterProvider;
    private final Method getRegistration;
    private final Method getRegistrations;
    private final Method load;
    private final ArrayList<Entry> entries = new ArrayList<>();
    private final IdentityHashMap<Object, Object> owners = new IdentityHashMap<>();

    public BukkitServicesHost(ClassLoader trustedApi) throws ReflectiveOperationException {
        Objects.requireNonNull(trustedApi);
        manager = Class.forName("org.bukkit.plugin.ServicesManager", false, trustedApi);
        plugin = Class.forName("org.bukkit.plugin.Plugin", false, trustedApi);
        priority = Class.forName("org.bukkit.plugin.ServicePriority", false, trustedApi);
        var registration = Class.forName("org.bukkit.plugin.RegisteredServiceProvider", false, trustedApi);
        if (!manager.isInterface() || !plugin.isInterface() || !priority.isEnum() ||
            manager.getClassLoader() != trustedApi || plugin.getClassLoader() != trustedApi ||
            priority.getClassLoader() != trustedApi || registration.getClassLoader() != trustedApi)
            throw new IllegalArgumentException("unexpected trusted Bukkit API class identities");
        witness = registration.getConstructor(Class.class, Object.class, priority, plugin);
        register = exact("register", void.class, Class.class, Object.class, plugin, priority);
        unregisterAll = exact("unregisterAll", void.class, plugin);
        unregisterProvider = exact("unregister", void.class, Class.class, Object.class);
        getRegistration = exact("getRegistration", registration, Class.class);
        getRegistrations = exact("getRegistrations", Collection.class, Class.class);
        load = exact("load", Object.class, Class.class);
    }

    private Method exact(String name, Class<?> returns, Class<?>... args) throws ReflectiveOperationException {
        var method = manager.getMethod(name, args);
        if (method.getReturnType() != returns) throw new NoSuchMethodException("Bukkit ABI mismatch " + name);
        return method;
    }

    private void requireHostThread() {
        if (Thread.currentThread() != hostThread) throw new IllegalStateException("foreign Bukkit service thread");
    }

    /** Called only by the host after admitting a fresh plugin instance. */
    public synchronized Object admit(Object owner) {
        requireHostThread();
        if (!plugin.isInstance(owner) || owners.containsKey(owner) || owners.size() >= CAP)
            throw new IllegalArgumentException("invalid or duplicate Bukkit service owner");
        // Scope by object identity, not equals/hashCode supplied by plugin code.
        var view = Proxy.newProxyInstance(manager.getClassLoader(), new Class<?>[] {manager},
            (proxy, method, args) -> invoke(owner, proxy, method, args));
        owners.put(owner, view);
        return view;
    }

    /** Called by the host even when plugin disable throws. */
    public synchronized void retire(Object owner) {
        requireHostThread();
        if (owners.remove(owner) != null) entries.removeIf(entry -> entry.owner == owner);
    }

    private synchronized Object invoke(Object owner, Object proxy, Method method, Object[] args)
            throws ReflectiveOperationException {
        if (method.getDeclaringClass() == Object.class) {
            return switch (method.getName()) {
                case "toString" -> "MoreCore scoped Bukkit services";
                case "hashCode" -> System.identityHashCode(proxy);
                case "equals" -> proxy == args[0];
                default -> throw new UnsupportedOperationException("unsupported object operation");
            };
        }
        requireHostThread();
        if (owners.get(owner) != proxy || Thread.currentThread().getContextClassLoader() != owner.getClass().getClassLoader())
            throw new IllegalStateException("foreign or retired Bukkit service scope");
        if (method.equals(register)) {
            var service = (Class<?>) Objects.requireNonNull(args[0]);
            var provider = Objects.requireNonNull(args[1]);
            if (args[2] != owner || !service.isInstance(provider) || !priority.isInstance(args[3]) ||
                entries.size() >= CAP || entries.stream().anyMatch(e ->
                    e.type == service && e.provider == provider && e.owner == owner))
                throw new IllegalArgumentException("invalid, duplicate or foreign Bukkit registration");
            int rank = PRIORITIES.indexOf(((Enum<?>) args[3]).name());
            if (rank < 0) throw new IllegalArgumentException("unknown Bukkit service priority");
            var snapshot = witness.newInstance(service, provider, args[3], owner);
            entries.add(new Entry(service, provider, owner, rank, snapshot));
            return null;
        }
        if (method.equals(unregisterAll)) {
            if (args[0] != owner) throw new IllegalArgumentException("foreign Bukkit service removal");
            entries.removeIf(entry -> entry.owner == owner);
            return null;
        }
        if (method.equals(unregisterProvider)) {
            var service = (Class<?>) Objects.requireNonNull(args[0]);
            var provider = Objects.requireNonNull(args[1]);
            // Narrow Bukkit ABI: removing an absent/foreign registration is a no-op.
            entries.removeIf(entry -> entry.owner == owner && entry.type == service && entry.provider == provider);
            return null;
        }
        if (method.equals(getRegistration) || method.equals(getRegistrations) || method.equals(load)) {
            var service = (Class<?>) Objects.requireNonNull(args[0]);
            List<Entry> selected = entries.stream().filter(e -> e.type == service)
                .sorted(Comparator.comparingInt(Entry::priority).reversed()).toList();
            if (method.equals(getRegistrations)) return selected.stream().map(Entry::witness).toList();
            if (selected.isEmpty()) return null;
            return method.equals(load) ? selected.get(0).provider : selected.get(0).witness;
        }
        throw new UnsupportedOperationException("not admitted in the Bukkit service subset: " + method.getName());
    }
}
