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
class WorldgenNetherFluidSourcesThenLightProbe {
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
        var registry=registries.lookupOrThrow(Registries.PLACED_FEATURE);
        var steps=FeatureSorter.buildFeaturesPerStep(source.possibleBiomes().stream().toList(),b->b.value().getGenerationSettings().features(),true);
        int[] counts = new int[5];
        var oreCells=new LinkedHashSet<BlockPos>();
        boolean[] ore={false};
        long[] hash = {0xcbf29ce484222325L};
        int x=origin.getMinBlockX(),z=origin.getMinBlockZ();
        out.printf("seed %d %d %d%n",seed,origin.x,origin.z);
        var proxy=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),new Class<?>[]{WorldGenLevel.class},(p,m,a)-> {
            if(m.getName().equals("getMinY"))return 0;
            if(m.getName().equals("getMaxY"))return 255;
            if(m.getName().equals("getHeight")){
                if(a==null)return 256;
                if(!ore[0] && (counts[1]!=0 || a[0]!=net.minecraft.world.level.levelgen.Heightmap.Types.MOTION_BLOCKING))
                    throw new AssertionError("unexpected late scan or wrong heightmap");
                int bx=(int)a[1],bz=(int)a[2];
                int h=slot(chunks,origin,Math.floorDiv(bx,16),Math.floorDiv(bz,16))
                    .getHeight((net.minecraft.world.level.levelgen.Heightmap.Types)a[0],bx&15,bz&15)+1;
                if(!ore[0]) {counts[0]++;out.printf("scan %d %d %d%n",bx,bz,h);}
                return h;
            }
            if(m.getName().equals("getChunk"))return slot(chunks,origin,(int)a[0],(int)a[1]);
            if(m.getName().equals("getSectionIndex"))return height.getSectionIndex((int)a[0]);
            if(m.getName().equals("getSectionsCount"))return height.getSectionsCount();
            if(m.getName().equals("isOutsideBuildHeight"))return height.isOutsideBuildHeight((int)a[0]);
            var cell=(BlockPos)a[0];
            var target=slot(chunks,origin,Math.floorDiv(cell.getX(),16),Math.floorDiv(cell.getZ(),16));
            return switch(m.getName()){
                case "getBiome" -> {
                    counts[1]++;
                    out.printf("candidate %d %d %d%n",cell.getX(),cell.getY(),cell.getZ());
                    yield manager.getBiome(cell);
                }
                case "ensureCanWrite" -> {
                    if(ore[0] && cell instanceof BlockPos.MutableBlockPos) {
                        if(target.getBlockState(cell).is(Blocks.NETHERRACK)) oreCells.add(cell.immutable());
                    } else {
                        counts[2]++;
                        out.printf("accepted %d %d %d%n",cell.getX(),cell.getY(),cell.getZ());
                    }
                    yield true;
                }
                case "getBlockState" -> target.getBlockState(cell);
                case "setBlock" -> {
                    var state=(net.minecraft.world.level.block.state.BlockState)a[1];
                    int type;
                    if(state.equals(Blocks.LAVA.defaultBlockState()))type=1;
                    else if(state.is(Blocks.MAGMA_BLOCK))type=0;
                    else if(state.equals(Blocks.BASALT.defaultBlockState()))type=2;
                    else if(state.is(Blocks.BLACKSTONE))type=3;
                    else throw new AssertionError("different native replacement state");
                    if(!a[2].equals(3) && !(state.is(Blocks.LAVA) && a[2].equals(2)))
                        throw new AssertionError("different native update flags");
                    target.setBlockState(cell,state);
                    counts[3]++;
                    if(Math.floorDiv(cell.getX(),16)!=origin.x ||Math.floorDiv(cell.getZ(),16)!=origin.z) counts[4]++;
                    for(int word:new int[]{cell.getX(),cell.getY(),cell.getZ(),type})
                        hash[0]=(hash[0]^Integer.toUnsignedLong(word))*0x100000001b3L;
                    yield true;
                }
                case "isEmptyBlock" -> target.getBlockState(cell).isAir();
                case "scheduleTick" -> {
                    if(a[1]!=net.minecraft.world.level.material.Fluids.LAVA || !a[2].equals(0)
                        || !target.getBlockState(cell).is(Blocks.LAVA))throw new AssertionError("unexpected spring tick");
                    event(out,"tick",cell); yield null;
                }
                default -> throw new AssertionError(m.getName());
            };
        });
        var order=args.length>3 && args[3].equals("delta-late")
            ? List.of("basalt_blobs","blackstone_blobs","spring_delta","spring_open","ore_magma","spring_closed_double","spring_closed","delta")
            : args.length>3 && args[3].equals("reverse") ? List.of("spring_delta","spring_open","spring_closed_double","spring_closed","delta","basalt_blobs","blackstone_blobs","ore_magma")
            : List.of("delta","basalt_blobs","blackstone_blobs","spring_delta","spring_open","ore_magma","spring_closed_double","spring_closed");
        for(String name:order) {
            if(args.length>3 && args[3].equals("no-springs") && name.startsWith("spring_"))continue;
            int step=name.equals("delta") ? 4 : 7;
            int index=switch(name){
                case "delta","basalt_blobs" -> 0;
                case "blackstone_blobs" -> 1;
                case "ore_magma" -> 11;
                case "spring_delta" -> 2;
                case "spring_open" -> 3;
                case "spring_closed_double" -> 12;
                case "spring_closed" -> 15;
                case "ore_gold_deltas" -> 13;
                case "ore_quartz_deltas" -> 14;
                case "ore_gold_nether" -> 19;
                case "ore_quartz_nether" -> 20;
                default -> throw new AssertionError(name);
            };
            ore[0]=name.equals("ore_magma");
            oreCells.clear();
            var key=ResourceKey.create(Registries.PLACED_FEATURE,Identifier.withDefaultNamespace(name));
            var placed=registry.getOrThrow(key).value();
            if(steps.get(step).indexMapping().applyAsInt(placed)!=index) throw new AssertionError("different native index");
            out.printf("variant %s%n",name);
            java.util.Arrays.fill(counts,0);
            hash[0]=0xcbf29ce484222325L;
            var featureRandom=new WorldgenRandom(new XoroshiroRandomSource(0));
            long decoration=featureRandom.setDecorationSeed(seed,x,z);
            featureRandom.setFeatureSeed(decoration,index,step);
            boolean grew=placed.placeWithBiomeCheck(proxy,generator,featureRandom,new BlockPos(x,0,z));
            if(ore[0]){
                int type=index==11?0:name.startsWith("ore_gold")?4:5;
                var output=type==0?Blocks.MAGMA_BLOCK:type==4?Blocks.NETHER_GOLD_ORE:Blocks.NETHER_QUARTZ_ORE;
                for(var at:oreCells){
                    var target=slot(chunks,origin,Math.floorDiv(at.getX(),16),Math.floorDiv(at.getZ(),16));
                    if(!target.getBlockState(at).is(output))continue;
                    counts[3]++;
                    if(!target.getPos().equals(origin))counts[4]++;
                    for(int word:new int[]{at.getX(),at.getY(),at.getZ(),type})
                        hash[0]=(hash[0]^Integer.toUnsignedLong(word))*0x100000001b3L;
                }
            }
            out.printf("end %b %d %d %d %d %d %016x %016x%n",grew,counts[0],counts[1],counts[2],counts[3],counts[4],hash[0],featureRandom.nextLong());
        }
        var after=relight(chunks,origin);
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
        try (var stream = WorldgenNetherFluidSourcesThenLightProbe.class.getResourceAsStream(path)) {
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
