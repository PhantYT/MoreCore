// Native placed-feature modifiers and actual BiomeFilter in Java 1.21.11.
// A terminal draw models RNG consumed by a callback before the next lazy origin.
import java.lang.reflect.Proxy;
import java.util.*;
import java.util.stream.Stream;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.levelgen.WorldgenRandom;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;
import net.minecraft.world.level.biome.FeatureSorter;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.biome.BiomeManager;
import net.minecraft.core.Holder;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.levelgen.placement.*;

class WorldgenNetherGlowstonePairProbe {
    public static void main(String[] args) {
        var out=System.out; SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
        var reg=VanillaRegistries.createLookup();
        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.parse("minecraft:nether"));
        var source=MultiNoiseBiomeSource.createFromPreset(reg.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator=new NoiseBasedChunkGenerator(source,reg.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        var biomes=reg.lookupOrThrow(Registries.BIOME);
        long seed=Long.MIN_VALUE;
        var state=RandomState.create(reg,NoiseGeneratorSettings.NETHER,seed);
        var manager=new BiomeManager((x,y,z)->source.getNoiseBiome(x,y,z,state.sampler()),BiomeManager.obfuscateSeed(seed));
        var map=new HashMap<BlockPos,BlockState>();
        var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),new Class<?>[]{WorldGenLevel.class},(p,m,a)->switch(m.getName()){
            case "getMinY" -> 0;
            case "ensureCanWrite" -> {
                var p0=(BlockPos)a[0];
                yield p0.getX()>=-16 && p0.getX()<32 && p0.getZ()>=-32 && p0.getZ()<16 && p0.getY()>=0 && p0.getY()<128;
            }
            case "getHeight" -> 256;
            case "getBiome" -> manager.getBiome((BlockPos)a[0]);
            case "isEmptyBlock" -> map.getOrDefault((BlockPos)a[0],Blocks.AIR.defaultBlockState()).isAir();
            case "getBlockState" -> map.getOrDefault((BlockPos)a[0],Blocks.AIR.defaultBlockState());
            case "setBlock" -> {
                var pos=((BlockPos)a[0]).immutable();
                if(pos.getX()<-16 || pos.getX()>=32 || pos.getZ()<-32 || pos.getZ()>=16 || pos.getY()<0 || pos.getY()>=128) throw new AssertionError("scratch extent");
                var block=(BlockState)a[1];
                if(!block.is(Blocks.GLOWSTONE)) throw new AssertionError("unexpected placement");
                out.printf("write %d %d %d%n",pos.getX(),pos.getY(),pos.getZ());
                map.put(pos,block); yield true;
            }
            default -> throw new AssertionError(m.getName());
        });
        var steps=FeatureSorter.buildFeaturesPerStep(source.possibleBiomes().stream().toList(),
            biome -> biome.value().getGenerationSettings().features(),true);
        for(boolean reversed:new boolean[]{false,true}) {
        out.printf("order %s%n", reversed ? "reverse" : "native");
        map.clear();
        map.put(new BlockPos(4,54,-2),Blocks.NETHERRACK.defaultBlockState());
        map.put(new BlockPos(4,52,-2),Blocks.BLACKSTONE.defaultBlockState());
        map.put(new BlockPos(6,51,-2),Blocks.GLOWSTONE.defaultBlockState());
        map.put(new BlockPos(7,53,-1),Blocks.BASALT.defaultBlockState());
        for (String name:reversed ? List.of("glowstone","glowstone_extra") : List.of("glowstone_extra","glowstone")) {
            out.printf("variant %s%n",name);
            var key=ResourceKey.create(Registries.PLACED_FEATURE,Identifier.parse("minecraft:"+name));
            var placed=reg.lookupOrThrow(Registries.PLACED_FEATURE).getOrThrow(key).value();
            var mods=placed.placement();
            if(mods.size()!=4 || !(mods.get(0) instanceof CountPlacement) || !(mods.get(1) instanceof InSquarePlacement)
                || !(mods.get(2) instanceof HeightRangePlacement) || !(mods.get(3) instanceof BiomeFilter)
                || !placed.feature().is(ResourceKey.create(Registries.CONFIGURED_FEATURE,Identifier.parse("minecraft:glowstone_extra"))))
                throw new AssertionError("changed default feature modifiers");
            var context=new PlacementContext(level,generator,Optional.of(placed));
            int step=-1,index=-1;
            for(int n=0;n<steps.size();n++) if(steps.get(n).features().contains(placed)) {
                if(step!=-1)throw new AssertionError("repeated feature");
                step=n; index=steps.get(n).indexMapping().applyAsInt(placed);
            }
            if(step<0||index<0)throw new AssertionError("missing feature");
            if(step!=7 || index!=(name.equals("glowstone_extra") ? 6:7)) throw new AssertionError("changed configured relative order");
            var random=new WorldgenRandom(new XoroshiroRandomSource(0));
            long decoration=random.setDecorationSeed(seed,0,-16);
            random.setFeatureSeed(decoration,index,step);
            Stream<BlockPos> positions=Stream.of(new BlockPos(0,0,-16));
            for(var modifier:mods) positions=positions.flatMap(p->modifier.getPositions(context,random,p));
            positions.forEachOrdered(p->{
                out.printf("candidate %d %d %d%n",p.getX(),p.getY(),p.getZ());
                boolean grew=placed.feature().value().place(level,generator,random,p);
                out.printf("result %s%n",grew);
            });
            out.printf("end %016x%n",random.nextLong());
        }
        }
    }
}
