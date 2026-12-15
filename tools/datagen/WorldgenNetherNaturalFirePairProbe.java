// Offline Java 1.21.11 reference for seeded Nether terrain after the default carver, not a server or world save.
// Run with the mapped 1.21.11 server classpath.
import com.mojang.serialization.Lifecycle;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.biome.BiomeManager;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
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
import java.util.ArrayList;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.biome.FeatureSorter;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;
import net.minecraft.world.level.levelgen.placement.PlacementContext;
class WorldgenNetherNaturalFirePairProbe {
    public static void main(String[] args) throws Exception {
        var out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        bindNativeSoulFireBases();
        var registries = VanillaRegistries.createLookup();
        var biomes = new MappedRegistry<Biome>(Registries.BIOME, Lifecycle.stable());
        registries.lookupOrThrow(Registries.BIOME).listElements()
            .forEach(b -> biomes.register(b.key(), b.value(), RegistrationInfo.BUILT_IN));
        var access = new RegistryAccess.ImmutableRegistryAccess(java.util.List.of(biomes.freeze()));
        var factory = PalettedContainerFactory.create(access);
        var height = LevelHeightAccessor.create(0, 256);
        var nativeConfig = registries.lookupOrThrow(Registries.CONFIGURED_CARVER).getOrThrow(Carvers.NETHER_CAVE).value();
        var config = withNativeTag((CaveCarverConfiguration) nativeConfig.config());
        if (args.length == 0) args = new String[] {"0", "0", "-16"};
        long seed = Long.parseLong(args[0]);
        var origin = new ChunkPos(Integer.parseInt(args[1]), Integer.parseInt(args[2]));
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
        // A controlled shelf on the native natural carved base forces an honest
        // soul-fire positive case while leaving the distant normal-fire sites natural.
        for(int x=-3;x<=11;x++) for(int z=-253;z<=-239;z++){
            int dx=Math.floorDiv(x,16)-origin.x,dz=Math.floorDiv(z,16)-origin.z;
            var at=chunks[(dz+1)*3+dx+1];
            at.setBlockState(new BlockPos(x,119,z),Blocks.SOUL_SOIL.defaultBlockState());
            at.setBlockState(new BlockPos(x,120,z),Blocks.AIR.defaultBlockState());
        }
        var center = chunks[4];
        var steps=FeatureSorter.buildFeaturesPerStep(source.possibleBiomes().stream().toList(),
            biome -> biome.value().getGenerationSettings().features(),true);
        var writes=new ArrayList<BlockPos>();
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
                case "getFluidState" -> target.getBlockState(at).getFluidState();
                case "setBlock" -> {
                    var block=(net.minecraft.world.level.block.state.BlockState)args0[1];
                    if(!(block.equals(Blocks.SOUL_FIRE.defaultBlockState()) || block.equals(Blocks.FIRE.defaultBlockState())) || !target.getBlockState(at).is(Blocks.AIR)) throw new AssertionError("unexpected write");
                    target.setBlockState(at,block);
                    writes.add(at.immutable());
                    yield true;
                }
                default -> throw new AssertionError(m.getName());
            };
        });
        out.printf("seed %d %d %d%n",seed,origin.x,origin.z);
        for(String name : java.util.List.of("patch_fire","patch_soul_fire")) {
            out.printf("variant %s%n",name);
            var key=ResourceKey.create(Registries.PLACED_FEATURE,Identifier.parse("minecraft:"+name));
            var placed=registries.lookupOrThrow(Registries.PLACED_FEATURE).getOrThrow(key).value();
            int index=steps.get(7).indexMapping().applyAsInt(placed);
            if(index!=(name.equals("patch_fire") ? 4 : 5)) throw new AssertionError("changed feature index");
            var decoration=new WorldgenRandom(new XoroshiroRandomSource(0));
            long salt=decoration.setDecorationSeed(seed,origin.getMinBlockX(),origin.getMinBlockZ());
            decoration.setFeatureSeed(salt,index,7);
            var placement = new PlacementContext(proxy,generator,Optional.of(placed));
            java.util.stream.Stream<BlockPos> positions=java.util.stream.Stream.of(new BlockPos(origin.getMinBlockX(),0,origin.getMinBlockZ()));
            for(var modifier:placed.placement()) positions=positions.flatMap(p->modifier.getPositions(placement,decoration,p));
            int[] counts = {0,0};
            positions.forEachOrdered(p->{
                writes.clear();
                placed.feature().value().place(proxy,generator,decoration,p);
                out.printf("origin %d %d %d %d%n",p.getX(),p.getY(),p.getZ(),writes.size());
                for(var at:writes)out.printf("write %d %d %d%n",at.getX(),at.getY(),at.getZ());
                counts[0]++; counts[1]+=writes.size();
            });
            out.printf("end %d %d %016x%n",counts[0],counts[1],decoration.nextLong());
        }
    }

    // Registry bootstrap does not perform the server's tag-reload phase. For this offline
    // fixture, resolve the exact native default tag from the mapped JAR, including nested tags.
    private static void readBlockTag(Identifier tag, Set<Identifier> active, Set<Identifier> blocks) throws Exception {
        if (!active.add(tag)) throw new AssertionError("recursive block tag " + tag);
        String path = "/data/" + tag.getNamespace() + "/tags/block/" + tag.getPath() + ".json";
        try (var stream = WorldgenNetherNaturalFirePairProbe.class.getResourceAsStream(path)) {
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

    // Bootstrap alone does not reload resource tags. Bind only the native vanilla
    // soul-fire support tag for the scratch level; the feature's own survival runs.
    private static void bindNativeSoulFireBases() throws Exception {
        var tag = net.minecraft.tags.BlockTags.SOUL_FIRE_BASE_BLOCKS;
        var bind = net.minecraft.core.Holder.Reference.class.getDeclaredMethod("bindTags", java.util.Collection.class);
        bind.setAccessible(true);
        var registry=net.minecraft.core.registries.BuiltInRegistries.BLOCK;
        try (var stream=WorldgenNetherNaturalFirePairProbe.class.getResourceAsStream("/data/minecraft/tags/block/soul_fire_base_blocks.json")) {
            if(stream==null) throw new AssertionError("missing native soul-fire support tag");
            var json=com.google.gson.JsonParser.parseReader(new java.io.InputStreamReader(stream,java.nio.charset.StandardCharsets.UTF_8));
            for(var entry:json.getAsJsonObject().getAsJsonArray("values")) {
                var holder=registry.get(Identifier.parse(entry.getAsString())).orElseThrow();
                var tags=new ArrayList<>(holder.tags().toList());
                if(!tags.contains(tag))tags.add(tag);
                bind.invoke(holder,tags);
            }
        }
        if(!net.minecraft.world.level.block.SoulFireBlock.canSurviveOnBlock(Blocks.SOUL_SOIL.defaultBlockState())
            || !net.minecraft.world.level.block.SoulFireBlock.canSurviveOnBlock(Blocks.SOUL_SAND.defaultBlockState()))
            throw new AssertionError("native survival tag not bound");
    }
}
