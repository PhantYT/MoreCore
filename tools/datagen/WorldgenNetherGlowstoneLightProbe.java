// Offline Java 1.21.11 reference for seeded Nether terrain after the default carver, not a server or world save.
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

import com.google.gson.JsonParser;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.util.BitSet;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.Set;
import java.util.List;
import java.util.Locale;
import java.util.function.Function;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.core.Holder;
import net.minecraft.core.HolderSet;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.data.worldgen.Carvers;
import net.minecraft.util.valueproviders.FloatProvider;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.levelgen.WorldgenRandom;
import net.minecraft.world.level.levelgen.carver.CarvingContext;
import net.minecraft.world.level.levelgen.carver.CaveCarverConfiguration;
import net.minecraft.world.level.levelgen.carver.WorldCarver;
import java.lang.reflect.Proxy;
import java.util.Optional;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.biome.FeatureSorter;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;
import net.minecraft.world.level.levelgen.placement.PlacementContext;
class WorldgenNetherGlowstoneLightProbe {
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
        var nativeConfig = registries.lookupOrThrow(Registries.CONFIGURED_CARVER).getOrThrow(Carvers.NETHER_CAVE).value();
        var config = withNativeTag((CaveCarverConfiguration) nativeConfig.config());
        long seed = 0;
        var origin = new ChunkPos(4, -16);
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
                var carving = new CarvingContext(generator,access,height,noiseChunk,random,noise.value().surfaceRule());
                var mask = chunk.getOrCreateCarvingMask();
                var caveRandom = new WorldgenRandom(new LegacyRandomSource(0));
                for (int dx=-8;dx<=8;dx++) for (int dz=-8;dz<=8;dz++) {
                    var at=new ChunkPos(pos.x+dx,pos.z+dz);
                    caveRandom.setLargeFeatureSeed(seed,at.x,at.z);
                    if (nativeConfig.isStartChunk(caveRandom)) {
                        WorldCarver.NETHER_CAVE.carve(carving,config,chunk,manager::getBiome,caveRandom,noiseChunk.aquifer(),at,mask);
                    }
                }
                chunks[i] = chunk;
            }
        }
        var center = chunks[4];
        var steps=FeatureSorter.buildFeaturesPerStep(source.possibleBiomes().stream().toList(),
            biome -> biome.value().getGenerationSettings().features(),true);
        var glowWrites=new int[]{0};
        var proxy=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),new Class<?>[]{WorldGenLevel.class},(p,m,args0)-> {
            switch(m.getName()) {
                case "getHeight": return 256;
                case "getMinY": return 0;
                default: break;
            }
            var at=(BlockPos)args0[0];
            int dx=Math.floorDiv(at.getX(),16)-origin.x,dz=Math.floorDiv(at.getZ(),16)-origin.z;
            if(Math.abs(dx)>1 || Math.abs(dz)>1 || at.getY()<0 || at.getY()>=256)
                throw new AssertionError("outside scratch neighborhood "+at);
            var target=chunks[(dz+1)*3+dx+1];
            return switch (m.getName()) {
                case "getBiome" -> manager.getBiome(at);
                case "ensureCanWrite" -> true;
                case "getBlockState" -> target.getBlockState(at);
                case "isEmptyBlock" -> target.getBlockState(at).isAir();
                case "setBlock" -> {
                    var block=(net.minecraft.world.level.block.state.BlockState)args0[1];
                    if(!block.is(Blocks.GLOWSTONE) || !target.getBlockState(at).isAir()) throw new AssertionError("unexpected write");
                    target.setBlockState(at,block);
                    glowWrites[0]++;
                    yield true;
                }
                default -> throw new AssertionError(m.getName());
            };
        });
        for(String name:java.util.List.of("glowstone_extra","glowstone")) {
            var key=ResourceKey.create(Registries.PLACED_FEATURE,Identifier.parse("minecraft:"+name));
            var placed=registries.lookupOrThrow(Registries.PLACED_FEATURE).getOrThrow(key).value();
            int index=steps.get(7).indexMapping().applyAsInt(placed);
            if(index!=(name.equals("glowstone_extra") ? 6:7)) throw new AssertionError("changed feature index");
            var decoration=new WorldgenRandom(new XoroshiroRandomSource(0));
            long salt=decoration.setDecorationSeed(seed,origin.getMinBlockX(),origin.getMinBlockZ());
            decoration.setFeatureSeed(salt,index,7);
            int before=glowWrites[0];
            placed.placeWithBiomeCheck(proxy,generator,decoration,new BlockPos(origin.getMinBlockX(),0,origin.getMinBlockZ()));
            out.printf("writes %s %d%n",name,glowWrites[0]-before);
        }
        for(var chunk : chunks) {
            var emittingBlocks = new int[] {0};
            chunk.findBlockLightSources((at, block) -> emittingBlocks[0]++);
            out.printf("sources %d %d %d%n", chunk.getPos().x, chunk.getPos().z, emittingBlocks[0]);
        }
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
    // Registry bootstrap does not perform the server's tag-reload phase. For this offline
    // fixture, resolve the exact native default tag from the mapped JAR, including nested tags.
    private static void readBlockTag(Identifier tag, Set<Identifier> active, Set<Identifier> blocks) throws Exception {
        if (!active.add(tag)) throw new AssertionError("recursive block tag " + tag);
        String path = "/data/" + tag.getNamespace() + "/tags/block/" + tag.getPath() + ".json";
        try (var stream = WorldgenNetherGlowstoneLightProbe.class.getResourceAsStream(path)) {
            if (stream == null) throw new AssertionError("missing native block tag " + path);
            var json = JsonParser.parseReader(new InputStreamReader(stream, StandardCharsets.UTF_8)).getAsJsonObject();
            for (var value : json.getAsJsonArray("values")) {
                String entry = value.getAsString();
                if (entry.startsWith("#")) readBlockTag(Identifier.parse(entry.substring(1)), active, blocks);
                else blocks.add(Identifier.parse(entry));
            }
        }
        active.remove(tag);
    }

    private static CaveCarverConfiguration withNativeTag(CaveCarverConfiguration config) throws Exception {
        Set<Identifier> tags = new LinkedHashSet<>();
        readBlockTag(Identifier.parse("minecraft:nether_carver_replaceables"), new HashSet<>(), tags);
        List<Holder<Block>> blocks = tags.stream()
            .<Holder<Block>>map(id -> BuiltInRegistries.BLOCK.get(id).orElseThrow()).toList();
        if (blocks.size() < 10) throw new AssertionError("incomplete native tag");
        var floor = CaveCarverConfiguration.class.getDeclaredField("floorLevel");
        floor.setAccessible(true);
        return new CaveCarverConfiguration(config.probability, config.y, config.yScale, config.lavaLevel,
            config.debugSettings, HolderSet.direct(blocks), config.horizontalRadiusMultiplier,
            config.verticalRadiusMultiplier, (FloatProvider) floor.get(config));
    }

}
