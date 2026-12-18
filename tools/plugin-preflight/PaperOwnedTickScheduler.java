// Probe-only subset of the actual Paper BukkitScheduler ABI. No timer, async or worker threads.
import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.List;
import org.bukkit.plugin.java.JavaPlugin;
import org.bukkit.scheduler.BukkitScheduler;
import org.bukkit.scheduler.BukkitTask;

final class PaperOwnedTickScheduler {
    private static final int CAP = 8;
    private final Thread host = Thread.currentThread();
    private final JavaPlugin owner;
    private final ClassLoader ownerLoader;
    private final BukkitScheduler scheduler;
    private final List<Task> pending = new ArrayList<>();
    private boolean closed;
    private boolean ticking;
    private int sequence;

    PaperOwnedTickScheduler(JavaPlugin owner) {
        this.owner = owner;
        this.ownerLoader = owner.getClass().getClassLoader();
        this.scheduler = (BukkitScheduler) Proxy.newProxyInstance(BukkitScheduler.class.getClassLoader(),
            new Class<?>[] {BukkitScheduler.class}, (proxy, method, args) -> {
                requireHost();
                if (closed || Thread.currentThread().getContextClassLoader() != ownerLoader)
                    throw new IllegalStateException("Scheduler route has no admitted owner");
                var types = method.getParameterTypes();
                if (method.getName().equals("runTask") && types.length == 2 && types[1] == Runnable.class) {
                    if (args[0] != owner || !owner.isEnabled() || !(args[1] instanceof Runnable callback) ||
                            callback.getClass().getClassLoader() != ownerLoader || pending.size() >= CAP ||
                            sequence == Integer.MAX_VALUE)
                        throw new IllegalStateException("Unadmitted Bukkit task");
                    var task = new Task(++sequence, callback);
                    pending.add(task);
                    return task;
                }
                if (method.getName().equals("cancelTasks") && types.length == 1) {
                    if (args[0] != owner) throw new IllegalArgumentException("Foreign task owner");
                    cancelAll();
                    return null;
                }
                throw new UnsupportedOperationException("Unsupported scheduler method: " + method.getName());
            });
    }

    private void requireHost() {
        if (Thread.currentThread() != host) throw new IllegalStateException("Foreign tick thread");
    }

    BukkitScheduler view() { return scheduler; }

    /** Dispatch a snapshot; callbacks queued by a running task cannot run in the same tick. */
    void tick() {
        requireHost();
        if (closed || ticking || !owner.isEnabled()) throw new IllegalStateException("Unadmitted tick");
        ticking = true;
        var thread = Thread.currentThread();
        var previous = thread.getContextClassLoader();
        thread.setContextClassLoader(ownerLoader);
        try {
            for (var task : List.copyOf(pending)) {
                if (!pending.remove(task)) continue;
                var callback = task.callback;
                task.callback = null;
                callback.run();
            }
        } catch (RuntimeException | Error failure) {
            retire();
            throw failure;
        } finally {
            thread.setContextClassLoader(previous);
            ticking = false;
        }
    }

    private void cancelAll() {
        for (var task : pending) {
            task.cancelled = true;
            task.callback = null;
        }
        pending.clear();
    }

    void retire() {
        requireHost();
        cancelAll();
        closed = true;
    }

    private final class Task implements BukkitTask {
        private final int id;
        private Runnable callback;
        private boolean cancelled;
        Task(int id, Runnable callback) { this.id = id; this.callback = callback; }
        @Override public int getTaskId() { return id; }
        @Override public JavaPlugin getOwner() { return owner; }
        @Override public boolean isSync() { return true; }
        @Override public boolean isCancelled() { return cancelled; }
        @Override public void cancel() {
            requireHost();
            if (Thread.currentThread().getContextClassLoader() != ownerLoader || closed)
                throw new IllegalStateException("Foreign or retired task");
            if (pending.remove(this)) {
                cancelled = true;
                callback = null;
            }
        }
    }
}
