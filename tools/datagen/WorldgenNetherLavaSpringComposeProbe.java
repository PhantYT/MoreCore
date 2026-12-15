// Java 1.21.11 native PlacedFeature.placeWithBiomeCheck; no real world or tick queue.
import java.lang.reflect.Proxy;
import java.util.*;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.WorldgenRandom;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.biome.FeatureSorter;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.material.Fluids;

class WorldgenNetherLavaSpringComposeProbe {
    public static void main(String[] args) {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var reg=VanillaRegistries.createLookup();
        var preset=ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.parse("minecraft:nether"));
        var source=MultiNoiseBiomeSource.createFromPreset(reg.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator=new NoiseBasedChunkGenerator(source,reg.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        var biomeNames=List.of("nether_wastes","warped_forest","soul_sand_valley","basalt_deltas","crimson_forest");
        var biomes=biomeNames.stream().map(name->reg.lookupOrThrow(Registries.BIOME)
            .getOrThrow(ResourceKey.create(Registries.BIOME,Identifier.parse("minecraft:"+name)))).toList();
        var steps=FeatureSorter.buildFeaturesPerStep(source.possibleBiomes().stream().toList(),
            biome->biome.value().getGenerationSettings().features(),true);
        var lava=Blocks.LAVA.defaultBlockState();
        for(String name:List.of("spring_delta","spring_open","spring_closed_double","spring_closed")){
            var placed=reg.lookupOrThrow(Registries.PLACED_FEATURE)
                .getOrThrow(ResourceKey.create(Registries.PLACED_FEATURE,Identifier.parse("minecraft:"+name))).value();
            var step=steps.get(7);
            int index=step.indexMapping().applyAsInt(placed);
            out.printf("feature %s %d",name,index);
            for(var biome:biomes) out.printf(" %s",generator.getBiomeGenerationSettings(biome).hasFeature(placed));
            out.println();
            var writes=new HashMap<BlockPos,BlockState>();
            var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                new Class<?>[]{WorldGenLevel.class},(p,m,a)-> {
                if(m.getName().equals("getMinY")) return 0;
                if(m.getName().equals("getHeight")) return 256;
                var at=(BlockPos)a[0];
                if(at.getX() < -17 || at.getX() > 0 || at.getZ() < 15 || at.getZ() > 32
                    || at.getY() < 0 || at.getY() >= 128) throw new AssertionError("outside spring fixture");
                return switch(m.getName()) {
                    case "getBiome" -> {
                        int n=Math.floorMod(at.getX()+at.getY()+at.getZ(),5);
                        event(out,"candidate",at);
                        yield biomes.get(n);
                    }
                    case "ensureCanWrite" -> {event(out,"accepted",at); yield true;}
                    case "getBlockState" -> writes.getOrDefault(at,original(at));
                    case "isEmptyBlock" -> writes.getOrDefault(at,original(at)).isAir();
                    case "setBlock" -> {
                        if(a[1]!=lava || !a[2].equals(2) || writes.put(at.immutable(),lava)!=null)
                            throw new AssertionError("unexpected spring placement");
                        event(out,"write",at); yield true;
                    }
                    case "scheduleTick" -> {
                        if(a[1]!=Fluids.LAVA || !a[2].equals(0) || writes.get(at)!=lava)
                            throw new AssertionError("unexpected spring tick");
                        event(out,"tick",at); yield null;
                    }
                    default -> throw new AssertionError(m.getName());
                };
            });
            var random=new WorldgenRandom(new XoroshiroRandomSource(0));
            long decoration=random.setDecorationSeed(0,-16,16);
            random.setFeatureSeed(decoration,index,7);
            boolean changed=placed.placeWithBiomeCheck(level,generator,random,new BlockPos(-16,0,16));
            out.printf("end %s %d %016x%n",changed,writes.size(),random.nextLong());
        }
    }
    private static BlockState original(BlockPos p){
        int n=Math.floorMod(p.getX()*17+p.getY()*71+p.getZ()*29,19);
        return (n==2 ? Blocks.CAVE_AIR : n==7 ? Blocks.AIR : Blocks.NETHERRACK).defaultBlockState();
    }
    private static void event(java.io.PrintStream out,String kind,BlockPos p){
        out.printf("%s %d %d %d%n",kind,p.getX(),p.getY(),p.getZ());
    }
}
