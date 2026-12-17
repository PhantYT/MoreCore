// Test input only. It is never discovered from a server's plugins directory.
package owned;

public final class ArchiveFixturePlugin {
    private static String trace = "initialized";
    static { System.setProperty("morecore.owned.lifecycle", trace); }

    private static void requireContext() {
        if (Thread.currentThread().getContextClassLoader() != ArchiveFixturePlugin.class.getClassLoader()) {
            throw new IllegalStateException("owned callback ran without its loader context");
        }
    }

    public static String privateResource() throws java.io.IOException {
        requireContext();
        try (var stream = Thread.currentThread().getContextClassLoader()
                .getResourceAsStream("owned/lifecycle-context.fixture")) {
            if (stream == null) throw new java.io.IOException("missing private archive resource");
            var bytes = stream.readNBytes(32);
            return new String(bytes, java.nio.charset.StandardCharsets.US_ASCII);
        }
    }

    private static String step(String before, String after) {
        requireContext();
        if (!trace.equals(before)) throw new IllegalStateException("owned callbacks out of order");
        trace += "," + after;
        return trace;
    }

    public static String load() { return step("initialized", "load"); }
    public static void loadFail() {
        step("initialized", "load-failed");
        throw new IllegalStateException("fixed load failure");
    }

    public static String observedTrace() {
        requireContext();
        return trace;
    }

    public static String enable() { return step("initialized,load", "enable"); }
    public static String stop() { return step("initialized,load,enable", "stop"); }

    public static void enableFail() {
        step("initialized,load", "enable-failed");
        throw new IllegalStateException("fixed enable failure");
    }

    public static String abortEnable() { return step("initialized,load,enable-failed", "abort"); }
}
