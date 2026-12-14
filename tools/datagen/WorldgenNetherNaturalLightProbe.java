// Offline Java 1.21.11 reference for seeded Nether terrain through the surface stage, not a server or world save.
// Run with the mapped 1.21.11 server classpath.
import com.mojang.serialization.Lifecycle;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.SectionPos;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.LightLayer;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.biome.BiomeManager;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.chunk.LightChunk;
import net.minecraft.world.level.chunk.LightChunkGetter;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.world.level.lighting.LevelLightEngine;
import net.minecraft.world.level.levelgen.Aquifer;
import net.minecraft.world.level.levelgen.DensityFunctions;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseChunk;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.WorldGenerationContext;
import net.minecraft.world.level.levelgen.blending.Blender;

class WorldgenNetherNaturalLightProbe {
    public static void main(String[] args) throws Exception {
        var out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries = VanillaRegistries.createLookup();
        var biomes = new MappedRegistry<Biome>(Registries.BIOME, Lifecycle.stable());
        registries.lookupOrThrow(Registries.BIOME).listElements()
            .forEach(b -> biomes.register(b.key(), b.value(), RegistrationInfo.BUILT_IN));
        var access = new RegistryAccess.ImmutableRegistryAccess(java.util.List.of(biomes.freeze()));
        var factory = PalettedContainerFactory.create(access);
        var height = LevelHeightAccessor.create(0, 256);
        long seed = 0;
        var origin = new ChunkPos(0, -16);
        var noise = registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER);
        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,
            Identifier.withDefaultNamespace("nether"));
        var source = MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator = new NoiseBasedChunkGenerator(source, noise);
        var context = new WorldGenerationContext(generator, height);
        var random = RandomState.create(registries, NoiseGeneratorSettings.NETHER, seed);
        var manager = new BiomeManager((qx, qy, qz) -> source.getNoiseBiome(qx, qy, qz, random.sampler()),
            BiomeManager.obfuscateSeed(seed));
        var marker = (DensityFunctions.BeardifierOrMarker) Class.forName(
            "net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];

        var chunks = new ProtoChunk[9];
        for (int z = -1; z <= 1; z++) {
            for (int x = -1; x <= 1; x++) {
                var pos = new ChunkPos(origin.x + x, origin.z + z);
                int i = (z + 1) * 3 + x + 1;
                var chunk = new ProtoChunk(pos, UpgradeData.EMPTY, height, factory, null);
                for (int lz = 0; lz < 16; lz++) {
                    for (int lx = 0; lx < 16; lx++) {
                        int wx = pos.getMinBlockX() + lx, wz = pos.getMinBlockZ() + lz;
                        var column = generator.getBaseColumn(wx, wz, height, random);
                        for (int y = 0; y < 128; y++) {
                            chunk.setBlockState(new BlockPos(wx, y, wz), column.getBlock(y));
                        }
                    }
                }
                chunk.fillBiomesFromNoise(source, random.sampler());
                var noiseChunk = new NoiseChunk(4, random, pos.getMinBlockX(), pos.getMinBlockZ(),
                    noise.value().noiseSettings(), marker, noise.value(),
                    (wx, y, wz) -> new Aquifer.FluidStatus(32, Blocks.LAVA.defaultBlockState()), Blender.empty());
                random.surfaceSystem().buildSurface(random, manager, biomes, false, context, chunk,
                    noiseChunk, noise.value().surfaceRule());
                chunks[i] = chunk;
                var emittingBlocks = new int[] {0};
                chunk.findBlockLightSources((at, block) -> emittingBlocks[0]++);
                out.printf("sources %d %d %d%n", pos.x, pos.z, emittingBlocks[0]);
            }
        }
        var center = chunks[4];
        var level = new LightChunkGetter() {
            public LightChunk getChunkForLighting(int x, int z) {
                int dx = x - origin.x, dz = z - origin.z;
                return Math.abs(dx) <= 1 && Math.abs(dz) <= 1 ? chunks[(dz + 1) * 3 + dx + 1] : null;
            }
            public BlockGetter getLevel() {
                return center;
            }
        };
        var engine = new LevelLightEngine(level, true, false);
        for (var chunk : chunks) {
            for (int section = 0; section < 16; section++) {
                if (!chunk.getSection(section).hasOnlyAir()) {
                    engine.updateSectionStatus(SectionPos.of(chunk.getPos(), section), false);
                }
            }
        }
        for (var chunk : chunks) {
            engine.propagateLightSources(chunk.getPos());
        }
        for (int i = 0; engine.hasLightWork(); i++) {
            if (i == 32) {
                throw new AssertionError("remaining light work");
            }
            engine.runLightUpdates();
        }
        var light = engine.getLayerListener(LightLayer.BLOCK);
        if (engine.getLightSectionCount() != 18 || engine.getMinLightSection() != -1) {
            throw new AssertionError("unexpected native light height");
        }
        for (int section = -1; section <= 16; section++) {
            var runs = new StringBuilder();
            int previous = -1, length = 0;
            int count = 0;
            int total = 0;
            for (int y = section * 16; y < (section + 1) * 16; y++) {
                for (int z = 0; z < 16; z++) {
                    for (int x = 0; x < 16; x++) {
                        int value = light.getLightValue(new BlockPos(origin.getMinBlockX() + x, y, origin.getMinBlockZ() + z));
                        if (value != previous) {
                            if (length != 0) {
                                appendRun(runs, length, previous);
                            }
                            previous = value;
                            length = 0;
                        }
                        length++;
                        if (value != 0) {
                            count++;
                        }
                        total += value;
                    }
                }
            }
            appendRun(runs, length, previous);
            out.printf("section %d %d %d %s%n", section, count, total, runs);
        }
    }

    // Each comma-delimited entry is an exact repeat count and one hex light nibble.
    private static void appendRun(StringBuilder runs, int length, int value) {
        if (!runs.isEmpty()) {
            runs.append(',');
        }
        runs.append(length).append(':').append(Integer.toHexString(value));
    }
}
