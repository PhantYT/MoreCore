// Repository-owned rehearsal driven by the offline phase plan, not Paper.
import java.util.ArrayList;
import java.util.List;

public final class J0OwnedPaperEnablePlan {
    private static final List<String> EXPECTED_PLAN = List.of(
        "construct:Provider", "construct:Consumer", "load:Provider", "load:Consumer",
        "startup:Consumer", "postworld:Provider");

    private static final class State {
        final List<String> trace = new ArrayList<>();
        boolean providerConstructed;
        boolean providerLoaded;
        boolean providerEnabled;
        boolean consumerConstructed;
        boolean consumerLoaded;
        boolean consumerEnabled;

        void require(boolean valid) {
            if (!valid) throw new AssertionError("owned phase barrier violated");
        }

        void execute(String step) {
            switch (step) {
                case "construct:Provider" -> {
                    require(!providerConstructed);
                    providerConstructed = true;
                }
                case "construct:Consumer" -> {
                    require(providerConstructed && !consumerConstructed && !providerLoaded);
                    consumerConstructed = true;
                }
                case "load:Provider" -> {
                    require(providerConstructed && consumerConstructed && !providerLoaded);
                    providerLoaded = true;
                }
                case "load:Consumer" -> {
                    require(providerLoaded && consumerConstructed && !consumerLoaded);
                    consumerLoaded = true;
                }
                case "startup:Consumer" -> {
                    require(providerLoaded && consumerLoaded && !providerEnabled && !consumerEnabled);
                    consumerEnabled = true;
                }
                case "postworld:Provider" -> {
                    require(providerLoaded && consumerEnabled && !providerEnabled);
                    providerEnabled = true;
                }
                default -> throw new AssertionError("unexpected fixed fixture step");
            }
            trace.add(step);
        }
    }

    public static void main(String[] args) {
        var entries = List.of(args);
        // No names, paths, callback targets or classes selected by caller data.
        if (!entries.equals(EXPECTED_PLAN)) {
            System.err.println("Owned phase rehearsal refused before any callback.");
            System.exit(2);
        }
        var state = new State();
        for (var entry : entries) state.execute(entry);
        state.require(state.providerEnabled && state.consumerEnabled);
        state.trace.forEach(System.out::println);
    }
}
