// Offline Java 1.21.11: intercept native Nether tunnel ellipsoid calls without excavating terrain.
// Vanilla runs the actual movement, sparsity, branch recursion and target reach checks.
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
import net.minecraft.util.Mth;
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
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.carver.CarvingContext;
import net.minecraft.world.level.levelgen.carver.CaveCarverConfiguration;
import net.minecraft.world.level.levelgen.carver.NetherWorldCarver;

class WorldgenNetherTunnelPathProbe {
    private static final class Probe extends NetherWorldCarver {
        private final PrintStream out;
        private int ellipsoids;

        Probe(PrintStream out) {
            super(CaveCarverConfiguration.CODEC);
            this.out = out;
        }

        void sample(CarvingContext context, CaveCarverConfiguration config, ProtoChunk target, Holder<Biome> holder,
                long seed, int x, int y, int z, float thickness, float yaw, float pitch, int steps) {
            ellipsoids = 0;
            var pos = target.getPos();
            out.printf(Locale.ROOT, "path %d %d %d %d %d %d %08x %08x %08x %d%n", seed, pos.x, pos.z, x, y, z,
                Float.floatToIntBits(thickness), Float.floatToIntBits(yaw), Float.floatToIntBits(pitch), steps);
            createTunnel(context, config, target, at -> holder, seed, null, x, y, z, 1, 1, thickness, yaw, pitch,
                0, steps, 5, target.getOrCreateCarvingMask(), (ctx, dx, dy, dz, blockY) -> false);
            out.printf(Locale.ROOT, "end %d%n", ellipsoids);
            if (target.getOrCreateCarvingMask().toArray().length != 0) {
                throw new AssertionError("unexpected scratch mask mutation");
            }
        }

        @Override
        protected boolean carveEllipsoid(CarvingContext context, CaveCarverConfiguration config,
                ChunkAccess chunk, Function<BlockPos, Holder<Biome>> biomes, Aquifer aquifer,
                double x, double y, double z, double horizontal, double vertical, CarvingMask mask, CarveSkipChecker skip) {
            ellipsoids++;
            out.printf(Locale.ROOT, "ellipsoid %016x %016x %016x %016x %016x%n",
                Double.doubleToLongBits(x), Double.doubleToLongBits(y), Double.doubleToLongBits(z),
                Double.doubleToLongBits(horizontal), Double.doubleToLongBits(vertical));
            return false; // Native createTunnel ignores the result.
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
        var state = RandomState.create(registries, NoiseGeneratorSettings.NETHER, 0);
        var context = new CarvingContext(generator, access, height, null, state, noise.value().surfaceRule());

        // Mth.sin receives double; a quarter-index offset checks the exact binary32 value
        // at every table slot without relying on a division/multiplication edge rounding.
        long trigHash = 0xcbf29ce484222325L;
        for (int i = 0; i < 65_536; i++) {
            var sample = Mth.sin((i + 0.25) / 10430.378350470453);
            trigHash = (trigHash ^ Integer.toUnsignedLong(Float.floatToRawIntBits(sample))) * 0x100000001b3L;
        }
        out.printf(Locale.ROOT, "trig %016x%n", trigHash);

        // Thin tubes, broad branched tubes, both damping branches, signed large coordinates,
        // a short thin path, and an immediate-distance-cull control.
        for (var spec : new long[][] {
            {0x9f1430c881cf7ba7L, -8, -21, -120, 119, -325, 0x3feff91b, 0x40a14841, 0x3d95223c, 88},
            {0x8000000000000023L, -1, -1, -11, 74, -14, 0x3f000000, 0x40ad81d1, 0xbd99999a, 100},
            {0x7fff000000000032L, 1_874_998, -1_874_998, 29_999_975, 40, -29_999_965, 0x40933333, 0x3f19999a, 0x3dcccccd, 90},
            {11, 0, -16, 7, 50, -248, 0x3f733333, 0x3f800000, 0xbdcccccd, 16},
            {11, 0, -16, 214, 50, -248, 0x3f733333, 0x3f800000, 0xbdcccccd, 16}
        }) {
            var target = new ProtoChunk(new ChunkPos((int) spec[1], (int) spec[2]), UpgradeData.EMPTY, height, factory, null);
            probe.sample(context, config, target, holder, spec[0], (int) spec[3], (int) spec[4], (int) spec[5],
                Float.intBitsToFloat((int) spec[6]), Float.intBitsToFloat((int) spec[7]), Float.intBitsToFloat((int) spec[8]),
                (int) spec[9]);
        }
    }
}
