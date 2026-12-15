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
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.Set;
import java.util.List;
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
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.biome.FeatureSorter;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;
import net.minecraft.core.SectionPos;
import net.minecraft.world.level.BlockGetter;
import net.minecraft.world.level.LightLayer;
import net.minecraft.world.level.chunk.LightChunk;
import net.minecraft.world.level.chunk.LightChunkGetter;
import net.minecraft.world.level.lighting.LevelLightEngine;
class WorldgenNetherMagmaThenLightProbe {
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
        var prior=relight(chunks,origin);
        var steps=FeatureSorter.buildFeaturesPerStep(source.possibleBiomes().stream().toList(),
            biome -> biome.value().getGenerationSettings().features(),true);
        var key=ResourceKey.create(Registries.PLACED_FEATURE,Identifier.withDefaultNamespace("ore_magma"));
        var placed=registries.lookupOrThrow(Registries.PLACED_FEATURE).getOrThrow(key).value();
        int index=steps.get(7).indexMapping().applyAsInt(placed);
        if(index!=11) throw new AssertionError("changed native index");
        var touched=new java.util.HashSet<BlockPos>();
        var candidates=new java.util.ArrayList<BlockPos>();
        var proxy=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),new Class<?>[]{WorldGenLevel.class},(p,m,a)-> {
            return switch (m.getName()) {
                case "getHeight" -> {
                    if(a==null) yield 256;
                    int x=(int)a[1],z=(int)a[2];
                    yield slot(chunks,origin,Math.floorDiv(x,16),Math.floorDiv(z,16))
                        .getHeight((net.minecraft.world.level.levelgen.Heightmap.Types)a[0],x&15,z&15)+1;
                }
                case "getMinY" -> 0;
                case "getSectionsCount" -> height.getSectionsCount();
                case "getSectionIndex" -> height.getSectionIndex((int)a[0]);
                case "isOutsideBuildHeight" -> height.isOutsideBuildHeight((int)a[0]);
                case "getChunk" -> slot(chunks,origin,(int)a[0],(int)a[1]);
                case "getBiome" -> {
                    var at=(BlockPos)a[0];
                    candidates.add(at.immutable());
                    yield manager.getBiome(at);
                }
                case "ensureCanWrite" -> {
                    var at=(BlockPos)a[0];
                    var target=slot(chunks,origin,Math.floorDiv(at.getX(),16),Math.floorDiv(at.getZ(),16));
                    if(at instanceof BlockPos.MutableBlockPos && target.getBlockState(at).is(Blocks.NETHERRACK))
                        touched.add(at.immutable());
                    yield true;
                }
                default -> throw new AssertionError(m.getName());
            };
        });
        out.printf("seed %d %d %d%n",seed,origin.x,origin.z);
        var decoration=new WorldgenRandom(new XoroshiroRandomSource(0));
        long salt=decoration.setDecorationSeed(seed,origin.getMinBlockX(),origin.getMinBlockZ());
        decoration.setFeatureSeed(salt,index,7);
        boolean grew=placed.placeWithBiomeCheck(proxy,generator,decoration,
            new BlockPos(origin.getMinBlockX(),0,origin.getMinBlockZ()));
        for(var at:candidates) event(out,"candidate",at);
        var writes=new java.util.TreeSet<String>();
        for(var at:touched) {
            var target=slot(chunks,origin,Math.floorDiv(at.getX(),16),Math.floorDiv(at.getZ(),16));
            if(target.getBlockState(at).is(Blocks.MAGMA_BLOCK))
                writes.add(String.format("write %d %d %d",at.getX(),at.getY(),at.getZ()));
        }
        writes.forEach(out::println);
        if(grew!=(!writes.isEmpty())) throw new AssertionError("inconsistent native trace");
        out.printf("end %d %d %016x%n",candidates.size(),writes.size(),decoration.nextLong());
        var after=relight(chunks,origin);
        int changed=0, edge=0, lower=0;
        for(int i=0;i<after.length;i++){
            int y=i/256-16,z=i/16%16,x0=i%16;
            if(prior[i]!=after[i]){
                changed++;
                if(x0==0 || x0==15 || z==0 || z==15) edge++;
                if(after[i]<prior[i]) lower++;
                out.printf("delta %d %d %d %d %d%n",x0,y,z,prior[i],after[i]);
            }
        }
        out.printf("light_changed %d %d %d%n",changed,edge,lower);
        for(int section=-1;section<=16;section++){
            var runs=new StringBuilder(); int prev=-1,len=0;
            for(int i=(section+1)*4096;i<(section+2)*4096;i++){
                int value=after[i];
                if(value!=prev){
                    if(len>0)appendRun(runs,len,prev);
                    prev=value;len=0;
                }
                len++;
            }
            appendRun(runs,len,prev);
            out.printf("light %d %s%n",section,runs);
        }

    }
    private static void appendRun(StringBuilder runs,int count,int value){
        if(!runs.isEmpty())runs.append(',');
        runs.append(count).append(':').append(Integer.toHexString(value));
    }
    private static int[] relight(ProtoChunk[] chunks,ChunkPos origin){
        var level=new LightChunkGetter(){
            public LightChunk getChunkForLighting(int x,int z){
                int dx=x-origin.x,dz=z-origin.z;
                return Math.abs(dx)<=1&&Math.abs(dz)<=1? chunks[(dz+1)*3+dx+1]:null;
            }
            public BlockGetter getLevel(){return chunks[4];}
        };
        var engine=new LevelLightEngine(level,true,false);
        for(var chunk:chunks)for(int sec=0;sec<16;sec++)
            if(!chunk.getSection(sec).hasOnlyAir())engine.updateSectionStatus(SectionPos.of(chunk.getPos(),sec),false);
        for(var chunk:chunks)engine.propagateLightSources(chunk.getPos());
        for(int i=0;engine.hasLightWork();i++){
            if(i==32)throw new AssertionError("remaining light work");
            engine.runLightUpdates();
        }
        var light=engine.getLayerListener(LightLayer.BLOCK);
        int[] values=new int[18*4096];
        for(int i=0;i<values.length;i++) values[i]=light.getLightValue(new BlockPos(origin.getMinBlockX()+i%16,i/256-16,origin.getMinBlockZ()+i/16%16));
        return values;
    }
    private static ProtoChunk slot(ProtoChunk[] chunks,ChunkPos origin,int x,int z) {
        int dx=x-origin.x,dz=z-origin.z;
        if(Math.abs(dx)>1 || Math.abs(dz)>1) throw new AssertionError("outside natural neighborhood");
        return chunks[(dz+1)*3+dx+1];
    }
    private static void event(PrintStream out,String kind,BlockPos p) {
        out.printf("%s %d %d %d%n",kind,p.getX(),p.getY(),p.getZ());
    }
    private static void readBlockTag(Identifier tag, Set<Identifier> active, Set<Identifier> blocks) throws Exception {
        if (!active.add(tag)) throw new AssertionError("recursive block tag " + tag);
        String path = "/data/" + tag.getNamespace() + "/tags/block/" + tag.getPath() + ".json";
        try (var stream = WorldgenNetherMagmaThenLightProbe.class.getResourceAsStream(path)) {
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
}
