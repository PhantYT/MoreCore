// Offline Java 1.21.11 reference for a featureless Nether fixture, not a server or world save.
// Run with the mapped 1.21.11 server classpath.
import com.mojang.serialization.Lifecycle;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.SectionPos;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.LightLayer;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.chunk.LightChunk;
import net.minecraft.world.level.chunk.LightChunkGetter;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.world.level.lighting.LevelLightEngine;

class WorldgenNetherBlockLightProbe {
    public static void main(String[] args) {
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
        var chunks = new ProtoChunk[9];
        for (int z = -1; z <= 1; z++) {
            for (int x = -1; x <= 1; x++) {
                int i = (z + 1) * 3 + x + 1;
                chunks[i] = new ProtoChunk(new ChunkPos(x, z), UpgradeData.EMPTY, height, factory, null);
            }
        }
        var center = chunks[4];
        chunks[3].setBlockState(new BlockPos(-1, 127, 7), Blocks.LAVA.defaultBlockState());
        chunks[0].setBlockState(new BlockPos(-1, 80, -1), Blocks.GLOWSTONE.defaultBlockState());
        chunks[5].setBlockState(new BlockPos(16, 1, 12), Blocks.LAVA.defaultBlockState());
        center.setBlockState(new BlockPos(0, 127, 7), Blocks.BASALT.defaultBlockState());
        center.setBlockState(new BlockPos(1, 127, 8), Blocks.BLACKSTONE.defaultBlockState());

        var level = new LightChunkGetter() {
            public LightChunk getChunkForLighting(int x, int z) {
                return Math.abs(x) <= 1 && Math.abs(z) <= 1 ? chunks[(z + 1) * 3 + x + 1] : null;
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
            long digest = 0xcbf29ce484222325L;
            int count = 0;
            int total = 0;
            for (int y = section * 16; y < (section + 1) * 16; y++) {
                for (int z = 0; z < 16; z++) {
                    for (int x = 0; x < 16; x++) {
                        int value = light.getLightValue(new BlockPos(x, y, z));
                        digest = (digest ^ value) * 0x100000001b3L;
                        if (value != 0) {
                            count++;
                        }
                        total += value;
                    }
                }
            }
            out.printf("section %d %016x %d %d%n", section, digest, count, total);
        }
        for (var p : new int[][] {
            {0, 127, 7}, {1, 127, 7}, {0, 128, 7}, {0, 140, 7}, {0, 141, 7},
            {0, 80, 0}, {15, 0, 12}, {15, -1, 12}, {15, -12, 12}, {15, -13, 12}
        }) {
            out.printf("block %d %d %d %d%n", p[0], p[1], p[2],
                light.getLightValue(new BlockPos(p[0], p[1], p[2])));
        }
    }
}
