package morecore.bridgefixture;

import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;

/** Closed JNI fixture. The native address is supplied solely by the linked test host. */
public final class FixedForeignCall {
    public static boolean test(long nativeAddress) throws Throwable {
        if (nativeAddress == 0) return false;
        var operation = Linker.nativeLinker().downcallHandle(MemorySegment.ofAddress(nativeAddress),
                FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.JAVA_LONG, ValueLayout.JAVA_INT));
        long token = 0x1020304050607080L;
        return (int) operation.invokeExact(token, 11) == 33
                && (int) operation.invokeExact(token, -1) == -1
                && (int) operation.invokeExact(token + (1L << 32), 11) == -1
                && (int) operation.invokeExact(token, 20) == 60;
    }
}
