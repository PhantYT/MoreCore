package morecore.bridgefixture;

import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;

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
        int owner = 17;
        long token = (long) begin.invokeExact(owner);
        if (token <= (1L << 32) || (long) begin.invokeExact(19) != 0L) return false;
        if ((int) operation.invokeExact(19, token, 11) != -1
                || (int) operation.invokeExact(owner, token, -1) != -1
                || (int) operation.invokeExact(owner, token + (1L << 32), 11) != -1
                || (int) end.invokeExact(19, token) != 0
                || (int) operation.invokeExact(owner, token, 11) != 33
                || (int) operation.invokeExact(owner, token, 20) != 60
                || (int) operation.invokeExact(owner, token, 1) != -1
                || (int) end.invokeExact(owner, token) != 1) return false;
        long fresh = (long) begin.invokeExact(owner);
        return fresh == token + 1
                && (int) operation.invokeExact(owner, token, 1) == -1
                && (int) operation.invokeExact(owner, fresh, 1) == 3
                && (int) end.invokeExact(owner, fresh) == 1
                && (int) operation.invokeExact(owner, fresh, 1) == -1;
    }
}
