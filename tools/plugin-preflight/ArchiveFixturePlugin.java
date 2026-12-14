// Test input only. It is never discovered from a server's plugins directory.
package owned;

public final class ArchiveFixturePlugin {
    private static String trace = "initialized";
    static { System.setProperty("morecore.owned.lifecycle", trace); }

    private static String step(String before, String after) {
        if (!trace.equals(before)) throw new IllegalStateException("owned callbacks out of order");
        trace += "," + after;
        return trace;
    }

    public static String load() { return step("initialized", "load"); }
    public static String enable() { return step("initialized,load", "enable"); }
    public static String stop() { return step("initialized,load,enable", "stop"); }

    public static void enableFail() {
        step("initialized,load", "enable-failed");
        throw new IllegalStateException("fixed enable failure");
    }

    public static String abortEnable() { return step("initialized,load,enable-failed", "abort"); }
}
