// Offline Java 1.21.11: intercept native Nether cave room/tunnel origins, not actual excavation.
// The Vanilla NetherWorldCarver still selects every system and samples all callback arguments.
import com.mojang.serialization.Lifecycle;
import java.io.PrintStream;
import java.util.List;
import java.util.Locale;
import java.util.function.Function;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Holder;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.data.worldgen.Carvers;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.biome.Biomes;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.chunk.CarvingMask;
import net.minecraft.world.level.chunk.ChunkAccess;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.world.level.levelgen.Aquifer;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.WorldgenRandom;
import net.minecraft.world.level.levelgen.carver.CarvingContext;
import net.minecraft.world.level.levelgen.carver.CaveCarverConfiguration;
import net.minecraft.world.level.levelgen.carver.NetherWorldCarver;

class WorldgenNetherCarverOriginsProbe {
    private static final class Probe extends NetherWorldCarver {
        private final PrintStream out;
        private int rooms;
        private int tunnels;

        Probe(PrintStream out) {
            super(CaveCarverConfiguration.CODEC);
            this.out = out;
        }

        @Override
        protected void createRoom(CarvingContext context, CaveCarverConfiguration config,
                ChunkAccess chunk, Function<BlockPos, Holder<Biome>> biomes, Aquifer aquifer,
                double x, double y, double z, float width, double yScale, CarvingMask mask, CarveSkipChecker skip) {
            if (yScale != 0.5) {
                throw new AssertionError("unexpected room scale");
            }
            rooms++;
            out.printf(Locale.ROOT, "room %d %d %d %08x%n", (int) x, (int) y, (int) z, Float.floatToIntBits(width));
        }

        @Override
        protected void createTunnel(CarvingContext context, CaveCarverConfiguration config,
                ChunkAccess chunk, Function<BlockPos, Holder<Biome>> biomes, long seed, Aquifer aquifer,
                double x, double y, double z, double xRadius, double yRadius, float thickness, float yaw, float pitch,
                int firstStep, int steps, double yScale, CarvingMask mask, CarveSkipChecker skip) {
            if (xRadius != 1 || yRadius != 1 || firstStep != 0 || yScale != 5) {
                throw new AssertionError("unexpected tunnel defaults");
            }
            tunnels++;
            out.printf(Locale.ROOT, "tunnel %d %d %d %016x %08x %08x %08x %d%n", (int) x, (int) y, (int) z, seed,
                Float.floatToIntBits(thickness), Float.floatToIntBits(yaw), Float.floatToIntBits(pitch), steps);
        }

    }

    public static void main(String[] args) {
        var out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries = VanillaRegistries.createLookup();
        var noise = registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER);
        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,
            Identifier.withDefaultNamespace("nether"));
        var source = MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator = new NoiseBasedChunkGenerator(source, noise);
        var height = LevelHeightAccessor.create(0, 256);
        var biomes = new MappedRegistry<Biome>(Registries.BIOME, Lifecycle.stable());
        registries.lookupOrThrow(Registries.BIOME).listElements()
            .forEach(b -> biomes.register(b.key(), b.value(), RegistrationInfo.BUILT_IN));
        var access = new RegistryAccess.ImmutableRegistryAccess(List.of(biomes.freeze()));
        var factory = PalettedContainerFactory.create(access);
        var holder = biomes.getOrThrow(Biomes.NETHER_WASTES);
        var configured = registries.lookupOrThrow(Registries.CONFIGURED_CARVER).getOrThrow(Carvers.NETHER_CAVE).value();
        var config = (CaveCarverConfiguration) configured.config();
        var probe = new Probe(out);
        var random = new WorldgenRandom(new LegacyRandomSource(0));
        for (long[] spec : new long[][] {
            {0, 0, -16}, {-1, -4, 7}, {Long.MIN_VALUE, -1_874_998, 1_874_998},
            {Long.MAX_VALUE, 1_874_998, -1_874_998}
        }) {
            long seed = spec[0];
            int x = (int) spec[1], z = (int) spec[2];
            var target = new ProtoChunk(new ChunkPos(x, z), UpgradeData.EMPTY, height, factory, null);
            var randomState = RandomState.create(registries, NoiseGeneratorSettings.NETHER, seed);
            var context = new CarvingContext(generator, access, height, null, randomState, noise.value().surfaceRule());
            if (context.getMinGenY() != 0 || context.getGenDepth() != 128) {
                throw new AssertionError("unexpected generation height");
            }
            out.printf(Locale.ROOT, "target %d %d %d%n", seed, x, z);
            int selected = 0;
            search:
            for (int dx = -8; dx <= 8; dx++) {
                for (int dz = -8; dz <= 8; dz++) {
                    var origin = new ChunkPos(x + dx, z + dz);
                    random.setLargeFeatureSeed(seed, origin.x, origin.z);
                    if (configured.isStartChunk(random)) {
                        out.printf(Locale.ROOT, "start %d %d%n", origin.x, origin.z);
                        probe.carve(context, config, target, at -> holder, random, null,
                            origin, target.getOrCreateCarvingMask());
                        if (++selected == 12) {
                            break search;
                        }
                    }
                }
            }
            if (selected != 12 || target.getOrCreateCarvingMask().toArray().length != 0) {
                throw new AssertionError("missing sampled starts or dirty scratch target");
            }
        }
        if (probe.rooms == 0 || probe.tunnels == 0) {
            throw new AssertionError("fixture must exercise both native callbacks");
        }
    }
}
