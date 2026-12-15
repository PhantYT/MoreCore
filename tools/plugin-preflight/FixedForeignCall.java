package morecore.bridgefixture;

import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.util.concurrent.atomic.AtomicReference;

/** Closed JNI fixture. All native addresses come directly from the linked test host. */
public final class FixedForeignCall {
    public static boolean test(long beginAddress, long operationAddress, long endAddress) throws Throwable {
        if (beginAddress == 0 || operationAddress == 0 || endAddress == 0) return false;
        var linker = Linker.nativeLinker();
        var begin = linker.downcallHandle(MemorySegment.ofAddress(beginAddress),
                FunctionDescriptor.of(ValueLayout.JAVA_LONG, ValueLayout.JAVA_INT));
        var operation = linker.downcallHandle(MemorySegment.ofAddress(operationAddress),
                FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.JAVA_INT, ValueLayout.JAVA_LONG, ValueLayout.JAVA_INT));
        var end = linker.downcallHandle(MemorySegment.ofAddress(endAddress),
                FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.JAVA_INT, ValueLayout.JAVA_LONG));
        int owner = Integer.MIN_VALUE; // High bit is identity, not a negative owner error.
        long token = (long) begin.invokeExact(owner);
        if (token == 0) return false;
        try {
            // This stand only admits the native platform thread that opened the scope.
            // Copying the full owner and token must not consume or close the original.
            var outcome = new AtomicReference<Throwable>();
            var other = Thread.ofPlatform().daemon().start(() -> {
                try {
                    if ((int) operation.invokeExact(owner, token, 11) != -1
                            || (int) end.invokeExact(owner, token) != 0) {
                        throw new AssertionError("foreign thread changed scope");
                    }
                } catch (Throwable failure) {
                    outcome.set(failure);
                }
            });
            other.join(5_000);
            if (other.isAlive()) throw new AssertionError("foreign thread probe did not finish");
            if (outcome.get() != null) throw new AssertionError("foreign thread probe failed", outcome.get());
            if (token <= (1L << 32) || (long) begin.invokeExact(19) != 0L
                    || (int) operation.invokeExact(19, token, 11) != -1
                    || (int) operation.invokeExact(owner, token, -1) != -1
                    || (int) operation.invokeExact(owner, token + (1L << 32), 11) != -1
                    || (int) end.invokeExact(19, token) != 0
                    || (int) operation.invokeExact(owner, token, 11) != 33
                    || (int) operation.invokeExact(owner, token, 20) != 60
                    || (int) operation.invokeExact(owner, token, 1) != -1) return false;
        } finally {
            if ((int) end.invokeExact(owner, token) != 1) throw new AssertionError("normal scope did not close");
        }

        long failed = (long) begin.invokeExact(owner);
        if (failed == 0) return false;
        try {
            try {
                if (failed != token + 1
                        || (int) operation.invokeExact(owner, token, 1) != -1
                        || (int) operation.invokeExact(owner, failed, 1) != 3) return false;
                throw new IllegalStateException("fixed Java callback failure");
            } finally {
                if ((int) end.invokeExact(owner, failed) != 1) throw new AssertionError("failed scope did not close");
            }
        } catch (IllegalStateException failure) {
            if (!"fixed Java callback failure".equals(failure.getMessage())) throw failure;
        }
        // The failed callback spent only one of its two calls; revocation, not
        // exhaustion, must reject its handle after unwinding through finally.
        if ((int) operation.invokeExact(owner, failed, 1) != -1) return false;

        long fresh = (long) begin.invokeExact(owner);
        if (fresh == 0) return false;
        try {
            return fresh == failed + 1
                    && (int) operation.invokeExact(owner, failed, 1) == -1
                    && (int) operation.invokeExact(owner, fresh, 1) == 3
                    && (int) operation.invokeExact(owner, fresh, 2) == 6
                    && (int) operation.invokeExact(owner, fresh, 1) == -1;
        } finally {
            if ((int) end.invokeExact(owner, fresh) != 1) throw new AssertionError("fresh scope did not close");
        }
    }
}
