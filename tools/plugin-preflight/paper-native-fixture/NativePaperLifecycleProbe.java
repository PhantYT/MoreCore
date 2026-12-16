package org.morecore.fixture.paper;

import org.bukkit.plugin.java.JavaPlugin;

/** Owned, dependency-free probe of the public Bukkit JavaPlugin callbacks. */
public final class NativePaperLifecycleProbe extends JavaPlugin {
    private enum Phase { NEW, LOADED, ENABLED, DISABLED }

    private Phase phase = Phase.NEW;

    @Override
    public void onLoad() {
        transition(Phase.NEW, Phase.LOADED, "onLoad");
    }

    @Override
    public void onEnable() {
        transition(Phase.LOADED, Phase.ENABLED, "onEnable");
    }

    @Override
    public void onDisable() {
        transition(Phase.ENABLED, Phase.DISABLED, "onDisable");
    }

    private void transition(Phase expected, Phase next, String callback) {
        if (phase != expected) {
            throw new IllegalStateException("MCORE_NATIVE_PAPER_PROBE unexpected phase " + phase + " at " + callback);
        }
        phase = next;
        getLogger().info("MCORE_NATIVE_PAPER_PROBE " + callback);
    }
}
