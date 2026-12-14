// Native placed-feature modifiers and actual BiomeFilter in Java 1.21.11.
// A terminal draw models RNG consumed by a callback before the next lazy origin.
import java.lang.reflect.Proxy;
import java.util.*;
import java.util.stream.Stream;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.core.BlockPos;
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

class WorldgenNetherGlowstoneBiomeProbe {
    public static void main(String[] args) {
        var out=System.out; SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
        var reg=VanillaRegistries.createLookup();
        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.parse("minecraft:nether"));
        var source=MultiNoiseBiomeSource.createFromPreset(reg.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator=new NoiseBasedChunkGenerator(source,reg.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        var biomes=reg.lookupOrThrow(Registries.BIOME);
        @SuppressWarnings("unchecked")
        var override=(Holder<Biome>[])new Holder<?>[1];
        var active=new BiomeManager[1];
        var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),new Class<?>[]{WorldGenLevel.class},(p,m,a)->switch(m.getName()){
            case "getMinY" -> 0;
            case "getHeight" -> 256;
            case "getBiome" -> override[0]==null ? active[0].getBiome((BlockPos)a[0]) : override[0];
            default -> throw new AssertionError(m.getName());
        });
        var steps=FeatureSorter.buildFeaturesPerStep(source.possibleBiomes().stream().toList(),
            biome -> biome.value().getGenerationSettings().features(),true);
        for (String name:List.of("glowstone","glowstone_extra")) {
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
            biomes.listElements().sorted(Comparator.comparing(b->b.key().identifier().toString())).forEach(b->{
                override[0]=b;
                boolean pass=mods.get(3).getPositions(context,new WorldgenRandom(new XoroshiroRandomSource(0)),BlockPos.ZERO).findAny().isPresent();
                out.printf("biome %s %s %s%n",name,b.key().identifier().getPath(),pass);
            });
            override[0]=null;
            for(long[] c:new long[][]{{0,-1,1},{-1,1_874_998,-1_874_998},{Long.MIN_VALUE,0,-1},{9,0,0}}) {
                long seed=c[0]; int x=(int)c[1],z=(int)c[2];
                var random=new WorldgenRandom(new XoroshiroRandomSource(0));
                long decoration=random.setDecorationSeed(seed,x*16,z*16);
                random.setFeatureSeed(decoration,index,step);
                var state=RandomState.create(reg,NoiseGeneratorSettings.NETHER,seed);
                active[0]=new BiomeManager((qx,qy,qz)->source.getNoiseBiome(qx,qy,qz,state.sampler()),BiomeManager.obfuscateSeed(seed));
                var text=new StringBuilder();
                Stream<BlockPos> positions=Stream.of(new BlockPos(x*16,0,z*16));
                for(var modifier:mods.subList(0,3)) positions=positions.flatMap(p->modifier.getPositions(context,random,p));
                positions.forEachOrdered(p->{
                    var biome=active[0].getBiome(p).unwrapKey().orElseThrow().identifier().getPath();
                    boolean pass=mods.get(3).getPositions(context,random,p).findAny().isPresent();
                    text.append(String.format(" %d,%d,%d:%s:%s",p.getX(),p.getY(),p.getZ(),biome,pass));
                });
                out.printf("seed %s %d %d %d %d %d %016x %016x%s%n",name,seed,x,z,index,step,decoration,random.nextLong(),text);
            }
        }
    }
}
