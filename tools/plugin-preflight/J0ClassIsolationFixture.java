// Fixed repository-owned classloader proof; no plugin archives or variable class names.
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.lang.reflect.InvocationTargetException;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.BrokenBarrierException;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.CyclicBarrier;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

public final class J0ClassIsolationFixture {
    private static final String OWNED = "morecore.bridgefixture.FixedJniCallback";
    private static final String RESOURCE = "/morecore/bridgefixture/FixedJniCallback.class";
    private static final int LIMIT = 8192;

    private static final class OwnedLoader extends ClassLoader {
        private final byte[] fixture;
        private final byte[] config;

        OwnedLoader(byte[] fixture, String config) {
            super(null); // retain access to bootstrap platform classes only
            this.fixture = fixture;
            this.config = config.getBytes(StandardCharsets.US_ASCII);
        }

        @Override
        public InputStream getResourceAsStream(String name) {
            if (name.equals("morecore/bridgefixture/fixed-config.txt")) return new ByteArrayInputStream(config);
            return super.getResourceAsStream(name);
        }

        @Override
        protected Class<?> findClass(String name) throws ClassNotFoundException {
            if (!OWNED.equals(name)) throw new ClassNotFoundException();
            return defineClass(name, fixture, 0, fixture.length);
        }
    }

    private static void require(boolean value) {
        if (!value) throw new IllegalStateException("owned class isolation mismatch");
    }

    private static int advance(Class<?> type, int expected, int next) throws ReflectiveOperationException {
        return (int) type.getMethod("advance", int.class, int.class).invoke(null, expected, next);
    }

    @FunctionalInterface
    private interface OwnedCall<T> {
        T run() throws ReflectiveOperationException;
    }

    // Only fixed owned callbacks are reachable. Nested invocations must restore
    // the immediate previous context, not a process-wide or default loader.
    private static <T> T scoped(Class<?> type, OwnedCall<T> call) throws ReflectiveOperationException {
        Thread caller = Thread.currentThread();
        ClassLoader saved = caller.getContextClassLoader();
        try {
            caller.setContextClassLoader(type.getClassLoader());
            require((boolean) type.getMethod("ownsThreadContext").invoke(null));
            return call.run();
        } finally {
            caller.setContextClassLoader(saved);
        }
    }

    private static int scopedAdvance(Class<?> type, int expected, int next) throws ReflectiveOperationException {
        return scoped(type, () -> advance(type, expected, next));
    }

    private static String scopedConfig(Class<?> type) throws ReflectiveOperationException {
        return scoped(type, () -> (String) type.getMethod("readOwnedConfig").invoke(null));
    }

    private static void meet(CyclicBarrier rendezvous) {
        try {
            rendezvous.await(3, TimeUnit.SECONDS);
        } catch (InterruptedException stopped) {
            Thread.currentThread().interrupt();
            throw new IllegalStateException("owned callback rendezvous interrupted", stopped);
        } catch (BrokenBarrierException | TimeoutException failed) {
            throw new IllegalStateException("owned callbacks did not overlap", failed);
        }
    }

    private static int overlappingOwnedCall(
        Class<?> type, String config, int from, int to, CyclicBarrier rendezvous
    ) throws ReflectiveOperationException {
        Thread caller = Thread.currentThread();
        ClassLoader saved = caller.getContextClassLoader();
        int updated = scoped(type, () -> {
            meet(rendezvous); // both threads now have different context loaders installed
            require(caller.getContextClassLoader() == type.getClassLoader());
            require(config.equals(type.getMethod("readOwnedConfig").invoke(null)));
            int phase = advance(type, from, to);
            meet(rendezvous); // neither exits its scoped context before the other's verification
            return phase;
        });
        require(caller.getContextClassLoader() == saved);
        return updated;
    }

    private static void scheduledOwnedContext(Class<?> left, Class<?> right) throws Exception {
        Thread caller = Thread.currentThread();
        ClassLoader host = caller.getContextClassLoader();
        // This worker is created lazily while submitting from the left callback.
        // Set the host context explicitly rather than inheriting the caller's loader.
        var scheduler = Executors.newSingleThreadExecutor(task -> {
            Thread worker = new Thread(task, "j0-owned-scheduler");
            worker.setContextClassLoader(host);
            return worker;
        });
        try {
            var scheduled = scoped(left, () -> {
                require(caller.getContextClassLoader() == left.getClassLoader());
                return scheduler.submit(() -> {
                    Thread worker = Thread.currentThread();
                    require(worker.getContextClassLoader() == host);
                    require(scoped(right, () -> {
                        require("mode=right".equals(right.getMethod("readOwnedConfig").invoke(null)));
                        return advance(right, 18, 19);
                    }) == 19);
                    require(worker.getContextClassLoader() == host);
                    return worker;
                });
            });
            require(caller.getContextClassLoader() == host);
            Thread worker = scheduled.get(5, TimeUnit.SECONDS);
            // Reuse the same worker for an unscoped host task, not a fresh thread.
            require(scheduler.submit(() -> {
                require(Thread.currentThread().getContextClassLoader() == host);
                return Thread.currentThread();
            }).get(5, TimeUnit.SECONDS) == worker);
            require(scopedAdvance(left, 10, 11) == 11);
        } finally {
            scheduler.shutdownNow();
            require(scheduler.awaitTermination(3, TimeUnit.SECONDS));
        }
    }

    private static void cancelOwnedScheduledCall(Class<?> right) throws Exception {
        ClassLoader host = Thread.currentThread().getContextClassLoader();
        var entered = new CountDownLatch(1);
        var blocked = new CountDownLatch(1);
        var restored = new AtomicBoolean();
        var scheduler = Executors.newSingleThreadExecutor(task -> {
            Thread thread = new Thread(task, "j0-owned-cancellation");
            thread.setContextClassLoader(host);
            return thread;
        });
        try {
            var task = scheduler.submit(() -> {
                try {
                    return scoped(right, () -> {
                        require("mode=right".equals(right.getMethod("readOwnedConfig").invoke(null)));
                        entered.countDown();
                        try {
                            if (!blocked.await(5, TimeUnit.SECONDS)) {
                                throw new IllegalStateException("owned callback was not interrupted");
                            }
                            return advance(right, 19, 20);
                        } catch (InterruptedException stopped) {
                            Thread.currentThread().interrupt();
                            throw new IllegalStateException("owned callback interrupted", stopped);
                        }
                    });
                } finally {
                    Thread current = Thread.currentThread();
                    restored.set(current.getContextClassLoader() == host && current.isInterrupted());
                }
            });
            require(entered.await(3, TimeUnit.SECONDS));
            require(task.cancel(true) && task.isCancelled());
            // The one-worker queue gives a join point after the canceled scope's finally block.
            require(scheduler.submit(() -> restored.get()
                && Thread.currentThread().getContextClassLoader() == host).get(5, TimeUnit.SECONDS));
        } finally {
            scheduler.shutdownNow();
            require(scheduler.awaitTermination(3, TimeUnit.SECONDS));
        }
        // The interrupted callback never advanced the owned static state.
        require(scopedAdvance(right, 19, 20) == 20);
        require(Thread.currentThread().getContextClassLoader() == host);
    }

    // A queued callback retains its original registration identity, not just its name.
    private record Registration(Class<?> type, String privateConfig, int phase) {}

    private static void replacedQueuedRegistration(Class<?> left, Class<?> right) throws Exception {
        ClassLoader host = Thread.currentThread().getContextClassLoader();
        var entered = new CountDownLatch(1);
        var release = new CountDownLatch(1);
        // Same logical slot, different instance identity after reload.
        var old = new Registration(left, "mode=left", 11);
        var replacement = new Registration(right, "mode=right", 20);
        var current = new java.util.concurrent.atomic.AtomicReference<>(old);
        var executor = Executors.newSingleThreadExecutor(task -> {
            Thread worker = new Thread(task, "j0-owned-reloaded-queue");
            worker.setContextClassLoader(host);
            return worker;
        });
        try {
            var barrier = executor.submit(() -> {
                entered.countDown();
                require(release.await(5, TimeUnit.SECONDS));
                return Thread.currentThread();
            });
            require(entered.await(3, TimeUnit.SECONDS));
            var stale = executor.submit(() -> dispatchRegistered(current, old, host));
            require(current.compareAndSet(old, replacement));
            var fresh = executor.submit(() -> dispatchRegistered(current, replacement, host));
            release.countDown();
            var worker = barrier.get(5, TimeUnit.SECONDS);
            require(stale.get(5, TimeUnit.SECONDS) == -1);
            require(fresh.get(5, TimeUnit.SECONDS) == 21);
            require(executor.submit(() -> {
                require(Thread.currentThread().getContextClassLoader() == host);
                return Thread.currentThread();
            }).get(5, TimeUnit.SECONDS) == worker);
            // The old work must not have advanced old or replacement state.
            require(scopedAdvance(left, 11, 12) == 12);
            require(scopedAdvance(right, 21, 22) == 22);
        } finally {
            release.countDown();
            executor.shutdownNow();
            require(executor.awaitTermination(3, TimeUnit.SECONDS));
        }
    }

    private static int dispatchRegistered(
            java.util.concurrent.atomic.AtomicReference<Registration> current,
            Registration expected, ClassLoader host) throws Exception {
        require(Thread.currentThread().getContextClassLoader() == host);
        if (current.get() != expected) return -1;
        return scoped(expected.type(), () -> {
            require(expected.privateConfig().equals(expected.type().getMethod("readOwnedConfig").invoke(null)));
            return advance(expected.type(), expected.phase(), expected.phase() + 1);
        });
    }

    // The registration and locally staged callback result share one atomic
    // slot. The result cannot be published with a check-then-write race.
    private record ResultSlot(Registration registration, String result) {}

    private static void replacedRunningRegistration(Class<?> left, Class<?> right) throws Exception {
        ClassLoader host = Thread.currentThread().getContextClassLoader();
        var entered = new CountDownLatch(1);
        var release = new CountDownLatch(1);
        var old = new ResultSlot(new Registration(left, "mode=left", 12), null);
        var next = new ResultSlot(new Registration(right, "mode=right", 22), null);
        var active = new AtomicReference<>(old);
        var executor = Executors.newSingleThreadExecutor(task -> {
            Thread worker = new Thread(task, "j0-owned-reloaded-result");
            worker.setContextClassLoader(host);
            return worker;
        });
        try {
            var pending = executor.submit(() -> {
                String staged = scopedConfig(old.registration().type());
                require(old.registration().privateConfig().equals(staged));
                entered.countDown();
                require(release.await(5, TimeUnit.SECONDS));
                require(Thread.currentThread().getContextClassLoader() == host);
                return active.compareAndSet(old, new ResultSlot(old.registration(), staged));
            });
            require(entered.await(3, TimeUnit.SECONDS));
            require(active.compareAndSet(old, next));
            release.countDown();
            require(!pending.get(5, TimeUnit.SECONDS) && active.get() == next);

            var fresh = executor.submit(() -> {
                String staged = scopedConfig(next.registration().type());
                require(Thread.currentThread().getContextClassLoader() == host);
                return active.compareAndSet(next, new ResultSlot(next.registration(), staged));
            });
            require(fresh.get(5, TimeUnit.SECONDS));
            require(active.get().registration() == next.registration()
                && next.registration().privateConfig().equals(active.get().result()));
        } finally {
            release.countDown();
            executor.shutdownNow();
            require(executor.awaitTermination(3, TimeUnit.SECONDS));
        }
    }

    private static void replacedCallbackContext(Class<?> left, Class<?> right) throws Exception {
        Thread caller = Thread.currentThread();
        ClassLoader saved = caller.getContextClassLoader();
        ClassLoader platform = ClassLoader.getPlatformClassLoader();
        require(saved != platform);
        try {
            for (ClassLoader previous : new ClassLoader[] {saved, null}) {
                caller.setContextClassLoader(previous);
                String config = scoped(left, () -> {
                    String value = (String) left.getMethod("replaceThreadContext", boolean.class).invoke(null, false);
                    require(caller.getContextClassLoader() == platform);
                    return value;
                });
                require("mode=left".equals(config) && caller.getContextClassLoader() == previous);
                try {
                    scoped(left, () -> left.getMethod("replaceThreadContext", boolean.class).invoke(null, true));
                    throw new AssertionError("context-changing callback did not fail");
                } catch (InvocationTargetException expected) {
                    require(expected.getCause() instanceof IllegalStateException
                        && "owned context replacement fixture failure".equals(expected.getCause().getMessage()));
                }
                require(caller.getContextClassLoader() == previous);
                require("mode=right".equals(scopedConfig(right)) && caller.getContextClassLoader() == previous);
            }
        } finally {
            caller.setContextClassLoader(saved);
        }
    }

    public static void main(String[] args) throws Exception {
        require(args.length == 0);
        byte[] image;
        try (var source = J0ClassIsolationFixture.class.getResourceAsStream(RESOURCE)) {
            if (source == null) throw new IOException("missing owned class bytes");
            image = source.readNBytes(LIMIT + 1);
            require(image.length > 0 && image.length <= LIMIT);
        }
        var a = new OwnedLoader(image, "mode=left");
        var b = new OwnedLoader(image, "mode=right");
        Class<?> left = a.loadClass(OWNED);
        Class<?> right = b.loadClass(OWNED);
        require(left == a.loadClass(OWNED));
        require(left != right && !left.isAssignableFrom(right));
        require(left.getClassLoader() == a && right.getClassLoader() == b);
        require(a.loadClass("java.lang.String") == String.class && b.loadClass("java.lang.String") == String.class);

        require(advance(left, 0, 3) == 3);
        require(advance(right, 0, 8) == 8);
        require(advance(left, 3, 5) == 5);
        require(advance(right, 8, 13) == 13);

        Thread caller = Thread.currentThread();
        ClassLoader original = caller.getContextClassLoader();
        require(scopedAdvance(left, 5, 6) == 6);
        require(caller.getContextClassLoader() == original);
        try {
            scopedAdvance(left, 0, 9);
            throw new IllegalStateException("unexpected successful fixture transition");
        } catch (InvocationTargetException expected) {
            require(expected.getCause() instanceof IllegalStateException);
        }
        require(caller.getContextClassLoader() == original);
        require(scopedAdvance(right, 13, 14) == 14);
        require(caller.getContextClassLoader() == original);
        System.out.println("J0 owned callback context: isolated on entry, restored after success and failure");

        require("mode=left".equals(scopedConfig(left)));
        require("mode=right".equals(scopedConfig(right)));
        require("mode=left".equals(scopedConfig(left)));
        require(caller.getContextClassLoader() == original);
        require(a.getResourceAsStream("J0ClassIsolationFixture.class") == null);
        try {
            left.getMethod("readOwnedConfig").invoke(null);
            throw new IllegalStateException("config callback unexpectedly ran without its context");
        } catch (InvocationTargetException expected) {
            require(expected.getCause() instanceof IOException);
        }
        System.out.println("J0 owned config: identical resource name isolated per loader; wrong context refused");

        require(scoped(left, () -> {
            require(caller.getContextClassLoader() == a);
            try {
                scopedAdvance(right, 0, 15);
                throw new IllegalStateException("unexpected nested transition");
            } catch (InvocationTargetException expected) {
                require(expected.getCause() instanceof IllegalStateException);
            }
            require(caller.getContextClassLoader() == a);
            require("mode=right".equals(scopedConfig(right)));
            require(caller.getContextClassLoader() == a);
            require("mode=left".equals(left.getMethod("readOwnedConfig").invoke(null)));
            return advance(left, 6, 7);
        }) == 7);
        require(caller.getContextClassLoader() == original);
        require(scopedAdvance(right, 14, 15) == 15);
        require(caller.getContextClassLoader() == original);
        System.out.println("J0 owned nested context: failed and successful inner calls restore the outer loader");

        var rendezvous = new CyclicBarrier(2);
        var callers = Executors.newFixedThreadPool(2);
        try {
            var leftCall = callers.submit(() -> overlappingOwnedCall(left, "mode=left", 7, 9, rendezvous));
            var rightCall = callers.submit(() -> overlappingOwnedCall(right, "mode=right", 15, 17, rendezvous));
            require(leftCall.get(7, TimeUnit.SECONDS) == 9);
            require(rightCall.get(7, TimeUnit.SECONDS) == 17);
        } finally {
            callers.shutdownNow();
            require(callers.awaitTermination(3, TimeUnit.SECONDS));
        }
        require(caller.getContextClassLoader() == original);
        require(scopedAdvance(left, 9, 10) == 10);
        require(scopedAdvance(right, 17, 18) == 18);
        System.out.println("J0 owned overlapping contexts: threads retain separate loaders, config and static state");

        scheduledOwnedContext(left, right);
        require(caller.getContextClassLoader() == original);
        System.out.println("J0 owned scheduler context: lazy worker starts and resumes in host scope, owned callback gets its own loader");

        cancelOwnedScheduledCall(right);
        System.out.println("J0 owned scheduler cancellation: running callback interrupted, worker context restored, no stale effect");

        replacedQueuedRegistration(left, right);
        require(caller.getContextClassLoader() == original);
        System.out.println("J0 owned scheduler replacement: queued old registration refused, replacement dispatched in its own loader");

        replacedRunningRegistration(left, right);
        require(caller.getContextClassLoader() == original);
        System.out.println("J0 owned scheduler result: replacement refuses an already-computed old callback result");

        replacedCallbackContext(left, right);
        require(caller.getContextClassLoader() == original);
        System.out.println("J0 owned callback context replacement: previous loader restored after success and failure, including null");

        try {
            a.loadClass("morecore.bridgefixture.NotOwned");
            throw new IllegalStateException("unexpected extra class");
        } catch (ClassNotFoundException expected) {
            System.out.println("J0 owned class identity: repeated stable; static state isolated; platform shared");
        }
    }
}
