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

class WorldgenNetherSoulFireComposeProbe {
    public static void main(String[] args) throws Exception {
        var out=System.out; SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
        bindNativeSoulFireBases();
        var reg=VanillaRegistries.createLookup();
        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.parse("minecraft:nether"));
        var source=MultiNoiseBiomeSource.createFromPreset(reg.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator=new NoiseBasedChunkGenerator(source,reg.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        var biomes=reg.lookupOrThrow(Registries.BIOME);
        long seed=0;
        var state=RandomState.create(reg,NoiseGeneratorSettings.NETHER,seed);
        var manager=new BiomeManager((x,y,z)->source.getNoiseBiome(x,y,z,state.sampler()),BiomeManager.obfuscateSeed(seed));
        var map=new HashMap<BlockPos,BlockState>();
        var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),new Class<?>[]{WorldGenLevel.class},(p,m,a)->switch(m.getName()){
            case "getMinY" -> 0;
            case "ensureCanWrite" -> {
                var p0=(BlockPos)a[0];
                yield p0.getX()>=-32 && p0.getX()<16 && p0.getZ()>=0 && p0.getZ()<48 && p0.getY()>=0 && p0.getY()<128;
            }
            case "getHeight" -> 256;
            case "getBiome" -> manager.getBiome((BlockPos)a[0]);
            case "isEmptyBlock" -> map.getOrDefault((BlockPos)a[0],floor((BlockPos)a[0])).isAir();
            case "getFluidState" -> floor((BlockPos)a[0]).getFluidState();
            case "getBlockState" -> map.getOrDefault((BlockPos)a[0],floor((BlockPos)a[0]));
            case "setBlock" -> {
                var pos=((BlockPos)a[0]).immutable();
                if(pos.getX()<-32 || pos.getX()>=16 || pos.getZ()<0 || pos.getZ()>=48 || pos.getY()<0 || pos.getY()>=128) throw new AssertionError("scratch extent");
                var block=(BlockState)a[1];
                if(!block.equals(Blocks.SOUL_FIRE.defaultBlockState())) throw new AssertionError("unexpected placement");
                out.printf("write %d %d %d%n",pos.getX(),pos.getY(),pos.getZ());
                map.put(pos,block); yield true;
            }
            default -> throw new AssertionError(m.getName());
        });
        var steps=FeatureSorter.buildFeaturesPerStep(source.possibleBiomes().stream().toList(),
            biome -> biome.value().getGenerationSettings().features(),true);
        for (String name:List.of("patch_soul_fire")) {
            var key=ResourceKey.create(Registries.PLACED_FEATURE,Identifier.parse("minecraft:"+name));
            var placed=reg.lookupOrThrow(Registries.PLACED_FEATURE).getOrThrow(key).value();
            var canonical=reg.lookupOrThrow(Registries.BIOME);
            for(String biome:List.of("nether_wastes","warped_forest","soul_sand_valley","basalt_deltas","crimson_forest")) {
                var holder=canonical.getOrThrow(ResourceKey.create(Registries.BIOME,Identifier.parse("minecraft:"+biome)));
                if(generator.getBiomeGenerationSettings(holder).hasFeature(placed)==biome.equals("crimson_forest"))
                    throw new AssertionError("unexpected native soul-fire membership: "+biome);
            }

            var mods=placed.placement();
            if(mods.size()!=4 || !(mods.get(0) instanceof CountPlacement) || !(mods.get(1) instanceof InSquarePlacement)
                || !(mods.get(2) instanceof HeightRangePlacement) || !(mods.get(3) instanceof BiomeFilter)
                || !placed.feature().is(ResourceKey.create(Registries.CONFIGURED_FEATURE,Identifier.parse("minecraft:patch_soul_fire"))))
                throw new AssertionError("changed default feature modifiers");
            var context=new PlacementContext(level,generator,Optional.of(placed));
            int step=-1,index=-1;
            for(int n=0;n<steps.size();n++) if(steps.get(n).features().contains(placed)) {
                if(step!=-1)throw new AssertionError("repeated feature");
                step=n; index=steps.get(n).indexMapping().applyAsInt(placed);
            }
            if(step!=7||index!=5)throw new AssertionError("missing feature");
            var random=new WorldgenRandom(new XoroshiroRandomSource(0));
            long decoration=random.setDecorationSeed(seed,-16,16);
            random.setFeatureSeed(decoration,index,step);
            Stream<BlockPos> positions=Stream.of(new BlockPos(-16,0,16));
            for(var modifier:mods) positions=positions.flatMap(p->modifier.getPositions(context,random,p));
            positions.forEachOrdered(p->{
                out.printf("candidate %d %d %d%n",p.getX(),p.getY(),p.getZ());
                boolean grew=placed.feature().value().place(level,generator,random,p);
                out.printf("result %s%n",grew);
            });
            out.printf("end %016x%n",random.nextLong());
        }
    }
    private static BlockState floor(BlockPos p) {
        if(p.getY()==44) return (Math.floorMod(p.getX()*7+p.getZ()*11,6)%2==0 ? Blocks.SOUL_SOIL : Blocks.SOUL_SAND).defaultBlockState();
        if(p.getY()==45 && Math.floorMod(p.getX()*7+p.getZ()*11,6)==4) return Blocks.CAVE_AIR.defaultBlockState();
        return Blocks.AIR.defaultBlockState();
    }
    // Bootstrap alone does not reload resource tags. Bind only the native vanilla
    // soul-fire support tag for the scratch level; the feature's own survival runs.
    private static void bindNativeSoulFireBases() throws Exception {
        var tag = net.minecraft.tags.BlockTags.SOUL_FIRE_BASE_BLOCKS;
        var bind = net.minecraft.core.Holder.Reference.class.getDeclaredMethod("bindTags", java.util.Collection.class);
        bind.setAccessible(true);
        var registry=net.minecraft.core.registries.BuiltInRegistries.BLOCK;
        try (var stream=WorldgenNetherSoulFireComposeProbe.class.getResourceAsStream("/data/minecraft/tags/block/soul_fire_base_blocks.json")) {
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
