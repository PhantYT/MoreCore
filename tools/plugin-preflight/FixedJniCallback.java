package morecore.bridgefixture;

/** Owned fixture for the isolated native probe, never used by the game server. */
public final class FixedJniCallback {
    private static volatile int phase;

    private FixedJniCallback() {}

    private static native int hostStep(int code);

    public static int exercise(int code) {
        return hostStep(code) + 64;
    }

    public static boolean ownsThreadContext() throws ClassNotFoundException {
        var type = FixedJniCallback.class;
        var loader = Thread.currentThread().getContextClassLoader();
        return loader == type.getClassLoader() && Class.forName(type.getName(), false, loader) == type;
    }

    public static int advance(int expected, int next) {
        if (phase != expected || next <= phase) {
            throw new IllegalStateException("unexpected fixture transition");
        }
        phase = next;
        return phase;
    }
}
