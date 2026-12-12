package morecore.bridgefixture;

/** Owned fixture for the isolated native probe, never used by the game server. */
public final class FixedJniCallback {
    private static int phase;

    private FixedJniCallback() {}

    public static int advance(int expected, int next) {
        if (phase != expected || next <= phase) {
            throw new IllegalStateException("unexpected fixture transition");
        }
        phase = next;
        return phase;
    }
}
