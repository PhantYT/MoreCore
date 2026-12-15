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
class WorldgenNetherNaturalDeltaProbe {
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
        var registry=registries.lookupOrThrow(Registries.CONFIGURED_FEATURE);
        var key=ResourceKey.create(Registries.CONFIGURED_FEATURE,Identifier.withDefaultNamespace("delta"));
        var configured=registry.getOrThrow(key).value();
        var cfg=(net.minecraft.world.level.levelgen.feature.configurations.DeltaFeatureConfiguration)configured.config();
        if(!(configured.feature() instanceof net.minecraft.world.level.levelgen.feature.DeltaFeature)
            || cfg.size().getMinValue()!=3 || cfg.size().getMaxValue()!=7
            || cfg.rimSize().getMinValue()!=0 || cfg.rimSize().getMaxValue()!=2
            || !cfg.rim().is(Blocks.MAGMA_BLOCK) || !cfg.contents().equals(Blocks.LAVA.defaultBlockState()))
            throw new AssertionError("different native delta config");
        int x=origin.getMinBlockX(),z=origin.getMinBlockZ();
        BlockPos at=null;
        for(int y=100;y>8;y--){
            var here=new BlockPos(x,y,z);
            var state=chunks[4].getBlockState(here);
            if((state.is(Blocks.NETHERRACK)||state.is(Blocks.BASALT)||state.is(Blocks.BLACKSTONE))
                && chunks[4].getBlockState(here.above()).isAir()
                && !chunks[4].getBlockState(here.below()).isAir()){
                boolean sides=true;
                for(var face:net.minecraft.core.Direction.Plane.HORIZONTAL){
                    var neighbor=here.relative(face);
                    sides &= !slot(chunks,origin,Math.floorDiv(neighbor.getX(),16),Math.floorDiv(neighbor.getZ(),16)).getBlockState(neighbor).isAir();
                }
                if(sides){at=here;break;}
            }
        }
        if(at==null)throw new AssertionError("no natural candidate");
        var proxy=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),new Class<?>[]{WorldGenLevel.class},(p,m,a)-> {
            var cell=(BlockPos)a[0];
            var target=slot(chunks,origin,Math.floorDiv(cell.getX(),16),Math.floorDiv(cell.getZ(),16));
            return switch(m.getName()){
                case "ensureCanWrite" -> true;
                case "getBlockState" -> {
                    var state=target.getBlockState(cell);
                    out.printf("read %d %d %d %s %b%n",cell.getX(),cell.getY(),cell.getZ(),
                        BuiltInRegistries.BLOCK.getKey(state.getBlock()).getPath(),state.isAir());
                    yield state;
                }
                case "setBlock" -> {
                    var state=(net.minecraft.world.level.block.state.BlockState)a[1];
                    if(!a[2].equals(3) || !(state.equals(cfg.contents()) || state.equals(cfg.rim())))
                        throw new AssertionError("different native delta write");
                    target.setBlockState(cell,state);
                    out.printf("write %d %d %d %s%n",cell.getX(),cell.getY(),cell.getZ(),BuiltInRegistries.BLOCK.getKey(state.getBlock()).getPath());
                    yield true;
                }
                default -> throw new AssertionError(m.getName());
            };
        });
        out.printf("seed %d %d %d%n",seed,origin.x,origin.z);
        for(var start:List.of(at,new BlockPos(x,150,z))){
            long probeSeed=9;
            var featureRandom=new LegacyRandomSource(probeSeed);
            out.printf("case %d %d %d %d%n",probeSeed,start.getX(),start.getY(),start.getZ());
            boolean grew=configured.place(proxy,generator,featureRandom,start);
            out.printf("end %b %016x%n",grew,featureRandom.nextLong());
        }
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
        try (var stream = WorldgenNetherNaturalDeltaProbe.class.getResourceAsStream(path)) {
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
