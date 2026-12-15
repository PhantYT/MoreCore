// Actual Java 1.21.11 OreFeature on bounded in-memory ProtoChunks.
import com.mojang.serialization.Lifecycle;
import java.lang.reflect.Proxy;
import java.util.*;
import net.minecraft.SharedConstants;
import net.minecraft.core.*;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.*;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.*;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.*;
import net.minecraft.world.level.levelgen.Heightmap;
import net.minecraft.world.level.levelgen.*;
import net.minecraft.world.level.biome.*;
import net.minecraft.world.level.levelgen.feature.configurations.OreConfiguration;

class WorldgenNetherMagmaOreComposeProbe {
    public static void main(String[] args) {
        var out=System.out;
        var err=System.err;
        try {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var regs=VanillaRegistries.createLookup();
        var biomes=new MappedRegistry<Biome>(Registries.BIOME,Lifecycle.stable());
        regs.lookupOrThrow(Registries.BIOME).listElements().forEach(b->biomes.register(b.key(),b.value(),RegistrationInfo.BUILT_IN));
        var factory=PalettedContainerFactory.create(new RegistryAccess.ImmutableRegistryAccess(List.of(biomes.freeze())));
        var name=Identifier.withDefaultNamespace("ore_magma");
        var placed=regs.lookupOrThrow(Registries.PLACED_FEATURE)
            .getOrThrow(ResourceKey.create(Registries.PLACED_FEATURE,name)).value();
        var preset=ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.withDefaultNamespace("nether"));
        var source=MultiNoiseBiomeSource.createFromPreset(regs.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator=new NoiseBasedChunkGenerator(source,regs.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        var steps=FeatureSorter.buildFeaturesPerStep(source.possibleBiomes().stream().toList(),b->b.value().getGenerationSettings().features(),true);
        int index=steps.get(7).indexMapping().applyAsInt(placed);
        if(index!=11) throw new AssertionError("unexpected magma index");
        var names=List.of("nether_wastes","warped_forest","soul_sand_valley","basalt_deltas","crimson_forest");
        var holders=names.stream().map(n->regs.lookupOrThrow(Registries.BIOME).getOrThrow(
            ResourceKey.create(Registries.BIOME,Identifier.withDefaultNamespace(n)))).toList();
        for(int i=0;i<names.size();i++) out.printf("biome %s %b%n",names.get(i),holders.get(i).value().getGenerationSettings().hasFeature(placed));
        for(long seed:new long[]{0,-1,42}) {
            var origin=new BlockPos(-16,0,16);
            int mode=1;
            var visited=new LinkedHashMap<BlockPos,Boolean>();
            var chunks=new HashMap<ChunkPos,ProtoChunk>();
            var height=LevelHeightAccessor.create(0,128);
            var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                new Class<?>[]{WorldGenLevel.class},(p,m,a)->switch(m.getName()){
                    case "getHeight" -> {
                        if(a!=null && a[0]!=Heightmap.Types.OCEAN_FLOOR_WG) throw new AssertionError("wrong heightmap");
                        yield 128;
                    }
                    case "getMinY" -> 0;
                    case "getBiome" -> {
                        var at=(BlockPos)a[0]; int n=Math.floorMod(at.getX()+at.getY()+at.getZ(),5);
                        out.printf("candidate %d %d %d %s%n",at.getX(),at.getY(),at.getZ(),names.get(n));
                        yield holders.get(n);
                    }
                    case "isOutsideBuildHeight" -> height.isOutsideBuildHeight((int)a[0]);
                    case "getSectionIndex" -> height.getSectionIndex((int)a[0]);
                    case "getSectionsCount" -> height.getSectionsCount();
                    case "ensureCanWrite" -> {
                        var at=((BlockPos)a[0]).immutable();
                        if(!(a[0] instanceof BlockPos.MutableBlockPos)) {
                            out.printf("accepted %d %d %d%n",at.getX(),at.getY(),at.getZ());
                            yield true;
                        }
                        boolean allowed=true;
                        visited.putIfAbsent(at,allowed);
                        yield allowed;
                    }
                    case "getChunk" -> chunks.computeIfAbsent(new ChunkPos((int)a[0],(int)a[1]),cp->{
                        if(Math.abs(cp.x-origin.getX()/16)>2 || Math.abs(cp.z-origin.getZ()/16)>2)
                            throw new AssertionError("outside scratch extent");
                        var c=new ProtoChunk(cp,UpgradeData.EMPTY,height,factory,null);
                        for(int y=17;y<=46;y++)
                            for(int x=cp.getMinBlockX();x<cp.getMinBlockX()+16;x++)
                                for(int z=cp.getMinBlockZ();z<cp.getMinBlockZ()+16;z++) {
                                    var at=new BlockPos(x,y,z);
                                    c.setBlockState(at,original(at,mode));
                                }
                        return c;
                    });
                    default -> throw new AssertionError(m.getName());
                });
            var rng=new WorldgenRandom(new XoroshiroRandomSource(0));
            long decoration=rng.setDecorationSeed(seed,origin.getX(),origin.getZ());
            rng.setFeatureSeed(decoration,index,7);
            out.printf("seed %d%n",seed);
            boolean grew=placed.placeWithBiomeCheck(level,generator,rng,origin);
            var sorted=new TreeSet<String>();
            for(var cell:visited.keySet()){
                var cp=new ChunkPos(Math.floorDiv(cell.getX(),16),Math.floorDiv(cell.getZ(),16));
                if(chunks.containsKey(cp)&&chunks.get(cp).getBlockState(cell).is(Blocks.MAGMA_BLOCK)){
                    sorted.add(String.format("write %d %d %d",cell.getX(),cell.getY(),cell.getZ()));
                }
            }
            sorted.forEach(out::println);
            if(grew!=(!sorted.isEmpty())) throw new AssertionError("write tally");
            out.printf("end %d %016x%n",sorted.size(),rng.nextLong());
        }
        } catch(Throwable t) {t.printStackTrace(err); throw t;}
    }
    private static BlockState original(BlockPos p,int mode) {
        if(mode!=1) return Blocks.NETHERRACK.defaultBlockState();
        return switch(Math.floorMod(p.getX()*17+p.getY()*71+p.getZ()*29,7)) {
            case 0 -> Blocks.AIR.defaultBlockState();
            case 1 -> Blocks.BASALT.defaultBlockState();
            default -> Blocks.NETHERRACK.defaultBlockState();
        };
    }
}
