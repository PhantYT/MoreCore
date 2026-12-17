package morecore.bridgefixture;

import java.io.IOException;
import java.nio.charset.StandardCharsets;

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

    public static String readOwnedConfig() throws IOException, ClassNotFoundException {
        if (!ownsThreadContext()) throw new IOException("fixture context does not own config");
        var loader = Thread.currentThread().getContextClassLoader();
        try (var stream = loader.getResourceAsStream("morecore/bridgefixture/fixed-config.txt")) {
            if (stream == null) throw new IOException("missing fixture config");
            var bytes = stream.readNBytes(17);
            if (bytes.length == 0 || bytes.length > 16) throw new IOException("invalid fixture config length");
            return new String(bytes, StandardCharsets.US_ASCII);
        }
    }

    public static String replaceThreadContext(boolean fail) throws IOException, ClassNotFoundException {
        String owned = readOwnedConfig();
        Thread.currentThread().setContextClassLoader(ClassLoader.getPlatformClassLoader());
        if (fail) throw new IllegalStateException("owned context replacement fixture failure");
        return owned;
    }

    // Closed, stateless cases for an owned native downcall, not a plugin callback.
    public static int placementDecision(int fixtureCase) {
        return switch (fixtureCase) {
            case 0, 4 -> 0;
            case 1 -> 1;
            case 2 -> 7;
            case 3 -> throw new IllegalStateException("owned placement fixture failure");
            default -> throw new IllegalArgumentException("unknown owned placement case");
        };
    }

    public static int advance(int expected, int next) {
        if (phase != expected || next <= phase) {
            throw new IllegalStateException("unexpected fixture transition");
        }
        phase = next;
        return phase;
    }
}
