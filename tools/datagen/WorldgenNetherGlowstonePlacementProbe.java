// Native placed-feature modifiers in Java 1.21.11, before the biome predicate.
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
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.levelgen.placement.*;

class WorldgenNetherGlowstonePlacementProbe {
    public static void main(String[] args) {
        var out=System.out; SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
        var reg=VanillaRegistries.createLookup();
        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.parse("minecraft:nether"));
        var source=MultiNoiseBiomeSource.createFromPreset(reg.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator=new NoiseBasedChunkGenerator(source,reg.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),new Class<?>[]{WorldGenLevel.class},(p,m,a)->switch(m.getName()){
            case "getMinY" -> 0;
            case "getHeight" -> 256;
            default -> throw new AssertionError(m.getName());
        });
        for (String name:List.of("glowstone","glowstone_extra")) {
            var key=ResourceKey.create(Registries.PLACED_FEATURE,Identifier.parse("minecraft:"+name));
            var placed=reg.lookupOrThrow(Registries.PLACED_FEATURE).getOrThrow(key).value();
            var mods=placed.placement();
            if(mods.size()!=4 || !(mods.get(0) instanceof CountPlacement) || !(mods.get(1) instanceof InSquarePlacement)
                || !(mods.get(2) instanceof HeightRangePlacement) || !(mods.get(3) instanceof BiomeFilter)
                || !placed.feature().is(ResourceKey.create(Registries.CONFIGURED_FEATURE,Identifier.parse("minecraft:glowstone_extra"))))
                throw new AssertionError("changed default feature modifiers");
            var context=new PlacementContext(level,generator,Optional.of(placed));
            for(long[] c:new long[][]{{0,-1,1},{-1,1_874_998,-1_874_998},{Long.MIN_VALUE,0,-1},{9,0,0}}) {
                long seed=c[0]; int x=(int)c[1],z=(int)c[2];
                var random=new LegacyRandomSource(seed);
                var text=new StringBuilder();
                Stream<BlockPos> positions=Stream.of(new BlockPos(x*16,0,z*16));
                for(var modifier:mods.subList(0,3)) positions=positions.flatMap(p->modifier.getPositions(context,random,p));
                positions.forEachOrdered(p->text.append(String.format(" %d,%d,%d:%d",p.getX(),p.getY(),p.getZ(),random.nextInt(7))));
                out.printf("%s %d %d %d %016x%s%n",name,seed,x,z,random.nextLong(),text);
            }
        }
    }
}
