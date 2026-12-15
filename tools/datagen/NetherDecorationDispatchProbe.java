import java.util.*;
import java.util.stream.Stream;
import java.lang.reflect.Proxy;
import java.util.function.Supplier;
import com.mojang.serialization.Lifecycle;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.core.*;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.*;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.*;
import net.minecraft.world.level.biome.*;
import net.minecraft.world.level.chunk.*;
import net.minecraft.world.level.levelgen.*;
import net.minecraft.world.level.levelgen.placement.*;
class NetherDecorationDispatchProbe {
    public static void main(String[] args) throws Exception {
        var out=System.out; var err=System.err;
        try {
            SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
            var reg=VanillaRegistries.createLookup();
            var preset=ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.withDefaultNamespace("nether"));
            var source=MultiNoiseBiomeSource.createFromPreset(reg.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
            var generator=new NoiseBasedChunkGenerator(source,reg.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
            var biomes=new MappedRegistry<Biome>(Registries.BIOME,Lifecycle.stable());
            reg.lookupOrThrow(Registries.BIOME).listElements().forEach(b->biomes.register(b.key(),b.value(),RegistrationInfo.BUILT_IN));
            var structures=new MappedRegistry<>(Registries.STRUCTURE,Lifecycle.stable());
            var features=new MappedRegistry<PlacedFeature>(Registries.PLACED_FEATURE,Lifecycle.stable());
            var nativeRegistry=reg.lookupOrThrow(Registries.PLACED_FEATURE);
            var ids=new IdentityHashMap<PlacedFeature,String>();
            nativeRegistry.listElements().forEach(f->ids.put(f.value(),f.key().identifier().getPath()));
            var access=new RegistryAccess.ImmutableRegistryAccess(List.of(biomes.freeze(),structures.freeze(),features.freeze()));
            var factory=PalettedContainerFactory.create(access);
            var height=LevelHeightAccessor.create(0,128);
            var steps=FeatureSorter.buildFeaturesPerStep(source.possibleBiomes().stream().toList(),b->b.value().getGenerationSettings().features(),true);
            List<FeatureSorter.StepFeatureData> spies=new ArrayList<>();
            for(int step=0;step<steps.size();step++){
                final int s=step;
                var real=steps.get(step);
                var list=new ArrayList<PlacedFeature>();
                for(var placed:real.features()) {
                    int i=real.indexMapping().applyAsInt(placed);
                    String name=ids.get(placed);
                    list.add(new PlacedFeature(placed.feature(),List.of(new PlacementModifier(){
                        public Stream<BlockPos> getPositions(PlacementContext c,RandomSource random,BlockPos origin){
                            out.printf("feature %d %d %s %d,%d,%d %016x%n",s,i,name,origin.getX(),origin.getY(),origin.getZ(),random.nextLong());
                            return Stream.empty();
                        }
                        public PlacementModifierType<?> type(){return PlacementModifierType.IN_SQUARE;}
                    })));
                }
                spies.add(new FeatureSorter.StepFeatureData(list,real.indexMapping()));
            }
            var field=ChunkGenerator.class.getDeclaredField("featuresPerStep"); field.setAccessible(true);
            field.set(generator,(Supplier<List<FeatureSorter.StepFeatureData>>)()->spies);
            var candidates=reg.lookupOrThrow(Registries.BIOME);
            String[] names={"nether_wastes","basalt_deltas","soul_sand_valley","plains","crimson_forest","warped_forest"};
            var holders=Arrays.stream(names).map(n->candidates.getOrThrow(ResourceKey.create(Registries.BIOME,Identifier.withDefaultNamespace(n)))).toList();
            var center=new ChunkPos(-3,4);
            for(int mode=0;mode<4;mode++){
                final int variant=mode;
                Map<ChunkPos,ProtoChunk> chunks=new HashMap<>();
                var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),new Class<?>[]{WorldGenLevel.class},(p,m,a)->switch(m.getName()){
                    case "getMinSectionY", "getMinY" -> 0;
                    case "getHeight" -> 128;
                    case "getSeed" -> -815L;
                    case "registryAccess" -> access;
                    case "setCurrentlyGenerating" -> null;
                    case "getChunk" -> {
                        int x=(int)a[0],z=(int)a[1];
                        var pos=new ChunkPos(x,z);
                        int dx=x-center.x,dz=z-center.z;
                        if(Math.abs(dx)>1||Math.abs(dz)>1) throw new AssertionError("extra neighbor");
                        yield chunks.computeIfAbsent(pos,k->{
                            var chunk=new ProtoChunk(k,UpgradeData.EMPTY,height,factory,null);
                            int biome=variant==0?0:variant==1?(dx==1&&dz==1?1:0):(dx==-1?2:3);
                            chunk.fillBiomesFromNoise((qx,qy,qz,sampler)->holders.get(variant==3 ? (qy>15 ? 4 : (dx==1 ? 5 : (dz==-1 ? 1 : (dx==-1 ? 2 : 0)))) : biome),Climate.empty());
                            return chunk;
                        });
                    }
                    default -> throw new AssertionError(m.getName());
                });
                out.printf("case %d%n",mode);
                generator.applyBiomeDecoration(level,level.getChunk(center.x,center.z),new StructureManager(level,new WorldOptions(-815L,false,false),null));
                if(chunks.size()!=9) throw new AssertionError("missing neighbors");
            }
        } catch(Throwable t){t.printStackTrace(err); throw t;}
    }
}
