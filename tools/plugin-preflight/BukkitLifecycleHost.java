// Clean-room admission of an already-initialized JavaPlugin from a trusted host factory.
// Does not load classes, call private init, or install a global Bukkit server.
import java.io.File;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.Objects;

public final class BukkitLifecycleHost {
    private final Thread hostThread = Thread.currentThread();
    private final Class<?> plugin;
    private final Class<?> server;
    private final Class<?> description;
    private final Method getServer;
    private final Method getDescription;
    private final Method getDataFolder;
    private final Method isEnabled;
    private final Method onLoad;
    private final Method setEnabled;
    private Session active;
    // Failed teardown cannot establish that the previous session is fully retired.
    private boolean quarantined;

    public interface Scope {
        void stage(Object plugin);
        void publish(Object plugin);
        void revoke(Object plugin);
    }

    public BukkitLifecycleHost(ClassLoader trustedApi) throws ReflectiveOperationException {
        Objects.requireNonNull(trustedApi);
        plugin = exactClass("org.bukkit.plugin.java.JavaPlugin", trustedApi);
        server = exactClass("org.bukkit.Server", trustedApi);
        description = exactClass("org.bukkit.plugin.PluginDescriptionFile", trustedApi);
        getServer = exact("getServer", server, true);
        getDescription = exact("getDescription", description, true);
        getDataFolder = exact("getDataFolder", File.class, true);
        isEnabled = exact("isEnabled", boolean.class, true);
        onLoad = exact("onLoad", void.class, false);
        // Paper's state transition invokes callbacks with the proper isEnabled value.
        // This method is an explicit Paper-internal ABI dependency, not Bukkit public lifecycle API.
        setEnabled = exact("setEnabled", void.class, true, boolean.class);
    }

    private static Class<?> exactClass(String name, ClassLoader host) throws ClassNotFoundException {
        var type = Class.forName(name, false, host);
        if (type.getClassLoader() != host) throw new IllegalArgumentException("foreign Bukkit API identity");
        return type;
    }

    private Method exact(String name, Class<?> returns, boolean requiredFinal, Class<?>... args)
            throws ReflectiveOperationException {
        var method = plugin.getMethod(name, args);
        int flags = method.getModifiers();
        if (method.getReturnType() != returns || Modifier.isStatic(flags) ||
            (requiredFinal && !Modifier.isFinal(flags)))
            throw new NoSuchMethodException("Bukkit lifecycle ABI mismatch " + name);
        return method;
    }

    private void requireHostThread() {
        if (Thread.currentThread() != hostThread) throw new IllegalStateException("foreign lifecycle thread");
    }

    /** Validation-only binding; expected identities come from the trusted provider, not plugin input. */
    public Session bind(Object instance, ClassLoader owner, Object expectedServer,
                        Object expectedDescription, File expectedFolder, Scope scope)
            throws ReflectiveOperationException {
        requireHostThread();
        if (quarantined) throw new IllegalStateException("Bukkit lifecycle host quarantined after failed teardown");
        if (active != null || !plugin.isInstance(instance) || owner == null ||
            owner == plugin.getClassLoader() || instance.getClass().getClassLoader() != owner ||
            !server.isInstance(expectedServer) || !description.isInstance(expectedDescription) ||
            expectedFolder == null || !expectedFolder.isAbsolute() || scope == null ||
            getServer.invoke(instance) != expectedServer || getDescription.invoke(instance) != expectedDescription ||
            !expectedFolder.equals(getDataFolder.invoke(instance)) || Boolean.TRUE.equals(isEnabled.invoke(instance)))
            throw new IllegalArgumentException("JavaPlugin not bound to the provisioned server/descriptor/folder");
        active = new Session(instance, owner, scope);
        return active;
    }

    public final class Session {
        private final Object instance;
        private final ClassLoader owner;
        private final Scope scope;
        private boolean closed;
        private boolean starting;
        private boolean running;
        private boolean staged;

        private Session(Object instance, ClassLoader owner, Scope scope) {
            this.instance = instance;
            this.owner = owner;
            this.scope = scope;
        }

        private Object scoped(Method method, Object... args) throws ReflectiveOperationException {
            var thread = Thread.currentThread();
            var before = thread.getContextClassLoader();
            thread.setContextClassLoader(owner);
            try {
                return method.invoke(instance, args);
            } finally {
                thread.setContextClassLoader(before);
            }
        }

        public void start() throws ReflectiveOperationException {
            requireHostThread();
            if (closed || starting || running || active != this) throw new IllegalStateException("invalid lifecycle start");
            starting = true;
            try {
                // Flag first so a partially staged host scope is still revoked.
                staged = true;
                scope.stage(instance);
                if (Boolean.TRUE.equals(isEnabled.invoke(instance))) throw new IllegalStateException("enabled during staging");
                scoped(onLoad);
                if (Boolean.TRUE.equals(isEnabled.invoke(instance))) throw new IllegalStateException("enabled during load");
                scoped(setEnabled, true);
                if (!Boolean.TRUE.equals(isEnabled.invoke(instance))) throw new IllegalStateException("not enabled");
                scope.publish(instance);
                if (!Boolean.TRUE.equals(isEnabled.invoke(instance))) throw new IllegalStateException("disabled during publication");
                running = true;
            } catch (ReflectiveOperationException | RuntimeException | Error failure) {
                try { close(); }
                catch (ReflectiveOperationException | RuntimeException | Error cleanup) {
                    if (cleanup != failure) failure.addSuppressed(cleanup);
                }
                throw failure;
            } finally {
                starting = false;
            }
        }

        public void stop() throws ReflectiveOperationException {
            requireHostThread();
            if (starting) throw new IllegalStateException("cannot stop during lifecycle start");
            close();
        }

        private void close() throws ReflectiveOperationException {
            if (closed) return;
            closed = true;
            running = false;
            Throwable failure = null;
            try {
                // Hide routes and revoke providers before the plugin's disable callback.
                if (staged) scope.revoke(instance);
            } catch (RuntimeException | Error revoke) {
                // Do not admit another session over a host with unresolved registrations.
                // Quarantine is terminal for this adapter; the owning host must dismantle
                // or replace the failed scope before accepting further plugins.
                quarantined = true;
                failure = revoke;
            }
            try {
                if (Boolean.TRUE.equals(isEnabled.invoke(instance))) scoped(setEnabled, false);
                if (Boolean.TRUE.equals(isEnabled.invoke(instance)))
                    throw new IllegalStateException("plugin remained enabled after disable");
            } catch (ReflectiveOperationException | RuntimeException | Error disable) {
                // The enabled bit does not prove that the disable callback finished.
                quarantined = true;
                if (failure == null) throw disable;
                if (failure != disable) failure.addSuppressed(disable);
            } finally {
                if (active == this) active = null;
            }
            if (failure instanceof RuntimeException revoke) throw revoke;
            if (failure instanceof Error revoke) throw revoke;
        }
    }
}
