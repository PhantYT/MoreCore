// Offline Java 1.21.11 reference: public API only, no world is loaded.
import net.minecraft.world.level.biome.BiomeManager;

class WorldgenBiomeZoomSeedProbe {
    public static void main(String[] args) {
        long[] seeds = {0, 1, -1, Long.MIN_VALUE, Long.MAX_VALUE, 0x0102030405060708L, -173_482_662L};
        for (long seed : seeds) {
            System.out.printf("%d %016x%n", seed, BiomeManager.obfuscateSeed(seed));
        }
    }
}
