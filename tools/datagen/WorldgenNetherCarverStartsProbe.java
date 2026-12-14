// Offline Java 1.21.11 reference: selection and initial random stream for the default Nether carver.
// Does not carve terrain or start a server. The loop order is that of NoiseBasedChunkGenerator.applyCarvers.
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.data.worldgen.Carvers;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.biome.Biomes;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.WorldgenRandom;

class WorldgenNetherCarverStartsProbe {
    public static void main(String[] args) {
        var out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registry = VanillaRegistries.createLookup().lookupOrThrow(Registries.BIOME);
        var carver = VanillaRegistries.createLookup().lookupOrThrow(Registries.CONFIGURED_CARVER)
            .getOrThrow(Carvers.NETHER_CAVE).value();
        for (var key : java.util.List.of(Biomes.NETHER_WASTES, Biomes.CRIMSON_FOREST,
            Biomes.WARPED_FOREST, Biomes.BASALT_DELTAS, Biomes.SOUL_SAND_VALLEY)) {
            var biome = registry.getOrThrow(key).value();
            var candidates = biome.getGenerationSettings().getCarvers().iterator();
            if (!candidates.hasNext() || !candidates.next().is(Carvers.NETHER_CAVE) || candidates.hasNext()) {
                throw new AssertionError("expected one default Nether carver for " + key.identifier());
            }
        }
        if (Float.floatToIntBits(carver.config().probability) != 0x3e4ccccd) {
            throw new AssertionError("unexpected default Nether starter probability");
        }

        var random = new WorldgenRandom(new LegacyRandomSource(0));
        for (long[] spec : new long[][] {
            {0, 0, -16}, {-1, -4, 7}, {Long.MIN_VALUE, -1_874_998, 1_874_998},
            {Long.MAX_VALUE, 1_874_998, -1_874_998}
        }) {
            long seed = spec[0];
            int x = (int) spec[1], z = (int) spec[2];
            var starts = new StringBuilder();
            int count = 0;
            for (int dx = -8; dx <= 8; dx++) {
                for (int dz = -8; dz <= 8; dz++) {
                    int atX = x + dx, atZ = z + dz;
                    random.setLargeFeatureSeed(seed, atX, atZ); // sole entry has index 0
                    if (carver.isStartChunk(random)) {
                        starts.append(String.format(" %d,%d,%016x", atX, atZ, random.nextLong()));
                        count++;
                    }
                }
            }
            out.printf("%d %d %d %d%s%n", seed, x, z, count, starts);
        }
    }
}
