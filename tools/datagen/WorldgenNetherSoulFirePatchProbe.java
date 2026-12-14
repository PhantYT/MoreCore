// Native Java 1.21.11 configured fire patch, without its outer biome placement schedule.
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
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
class WorldgenNetherSoulFirePatchProbe {
    public static void main(String[] args) throws Exception {
        var out=System.out; SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
        bindNativeSoulFireBases();
        var registries=VanillaRegistries.createLookup();
        var reg=registries.lookupOrThrow(Registries.CONFIGURED_FEATURE);
        var preset=ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.parse("minecraft:nether"));
        var source=MultiNoiseBiomeSource.createFromPreset(registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator=new NoiseBasedChunkGenerator(source,registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        String variant="patch_soul_fire";
        for(long seed:new long[]{0,-1,Long.MIN_VALUE}) {
            var feature=reg.getOrThrow(ResourceKey.create(Registries.CONFIGURED_FEATURE,Identifier.parse("minecraft:"+variant))).value();
            var blocks=new HashMap<BlockPos,BlockState>();
            var origin=new BlockPos(-1,70,15);
            var writes=new ArrayList<BlockPos>();
            var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),new Class<?>[]{WorldGenLevel.class},(proxy,method,params)->{
                if (method.getName().equals("getMinY")) return 0;
                if (method.getName().equals("getHeight")) return 256;
                var p=(BlockPos)params[0];
                int x=p.getX()-origin.getX(),y=p.getY()-origin.getY(),z=p.getZ()-origin.getZ();
                if(Math.abs(x)>8||Math.abs(z)>8||y < -5||y > 4) throw new AssertionError("outside fixture:"+p);
                int pattern=Math.floorMod(x*7+z*11,6);
                var original=y==-1 ? (pattern%3==0 ? Blocks.SOUL_SOIL : pattern%3==1 ? Blocks.SOUL_SAND : Blocks.NETHERRACK)
                    : y==0&&pattern==4 ? Blocks.CAVE_AIR : y==0&&pattern==5 ? Blocks.LAVA : Blocks.AIR;
                var state=blocks.getOrDefault(p,original.defaultBlockState());
                return switch(method.getName()) {
                    case "ensureCanWrite" -> true;
                    case "getBlockState" -> state;
                    case "getFluidState" -> state.getFluidState();
                    case "isEmptyBlock" -> state.isAir();
                    case "setBlock" -> {
                        var placed=(BlockState)params[1];
                        if(!state.is(Blocks.AIR) || !placed.is(Blocks.SOUL_FIRE))
                            throw new AssertionError("unexpected replacement");
                        writes.add(p.immutable());
                        blocks.put(p.immutable(),placed);
                        yield true;
                    }
                    default -> throw new AssertionError(method.getName());
                };
            });
            var random=new LegacyRandomSource(seed);
            boolean grew=feature.place(level,generator,random,origin);
            out.printf("%s %d %s %016x",variant,seed,grew,random.nextLong());
            for(var p:writes) out.printf(" %d,%d,%d",p.getX(),p.getY(),p.getZ());
            out.println();
        }
    }

    // Bootstrap alone does not reload resource tags. Bind only the native vanilla
    // soul-fire support tag for the scratch level; the feature's own survival runs.
    private static void bindNativeSoulFireBases() throws Exception {
        var tag = net.minecraft.tags.BlockTags.SOUL_FIRE_BASE_BLOCKS;
        var bind = net.minecraft.core.Holder.Reference.class.getDeclaredMethod("bindTags", java.util.Collection.class);
        bind.setAccessible(true);
        var registry=net.minecraft.core.registries.BuiltInRegistries.BLOCK;
        try (var stream=WorldgenNetherSoulFirePatchProbe.class.getResourceAsStream("/data/minecraft/tags/block/soul_fire_base_blocks.json")) {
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
