// Actual Java 1.21.11 configured scattered ore in an owned 7x7x7 scratch cube.
import java.lang.reflect.Proxy;
import java.util.*;
import net.minecraft.SharedConstants;
import net.minecraft.core.*;
import net.minecraft.core.registries.*;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.*;
import net.minecraft.server.Bootstrap;
import net.minecraft.tags.BlockTags;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.feature.ScatteredOreFeature;
import net.minecraft.world.level.levelgen.feature.configurations.OreConfiguration;

class WorldgenNetherAncientDebrisProbe {
    public static void main(String[] args) throws Exception {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var tag=BlockTags.BASE_STONE_NETHER;
        var bind=Holder.Reference.class.getDeclaredMethod("bindTags",Collection.class);
        bind.setAccessible(true);
        var tagged=new TreeSet<String>();
        try(var stream=WorldgenNetherAncientDebrisProbe.class.getResourceAsStream("/data/minecraft/tags/block/base_stone_nether.json")){
            var json=com.google.gson.JsonParser.parseReader(new java.io.InputStreamReader(stream,java.nio.charset.StandardCharsets.UTF_8));
            for(var entry:json.getAsJsonObject().getAsJsonArray("values")){
                String id=entry.getAsString(); tagged.add(id);
                var holder=BuiltInRegistries.BLOCK.get(Identifier.parse(id)).orElseThrow();
                var tags=new ArrayList<>(holder.tags().toList()); tags.add(tag);
                bind.invoke(holder,tags);
            }
        }
        out.println("tag "+String.join(" ",tagged));
        var registry=VanillaRegistries.createLookup().lookupOrThrow(Registries.CONFIGURED_FEATURE);
        var origin=new BlockPos(-16,21,15);
        for(String suffix:List.of("large","small")) {
            var key=ResourceKey.create(Registries.CONFIGURED_FEATURE,Identifier.withDefaultNamespace("ore_ancient_debris_"+suffix));
            var feature=registry.getOrThrow(key).value();
            var cfg=(OreConfiguration)feature.config();
            if(!(feature.feature() instanceof ScatteredOreFeature) || cfg.size!=(suffix.equals("large")?3:2)
                || cfg.discardChanceOnAirExposure!=1 || cfg.targetStates.size()!=1)
                throw new AssertionError("different native config");
            for(long[] testcase:new long[][]{{0,0},{7,1},{7,2},{7,3},{7,4},{7,5},{7,6},
                    {7,7},{7,8},{7,9},{7,10},{7,11},{7,12},{-1,13},{Long.MIN_VALUE,0}}){
                int mode=(int)testcase[1];
                var overlay=new HashMap<BlockPos,BlockState>();
                out.printf("case %s %d %d%n",suffix,testcase[0],mode);
                var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                    new Class<?>[]{WorldGenLevel.class},(p,m,a)-> {
                    var at=((BlockPos)a[0]).immutable();
                    var rel=at.subtract(origin);
                    if(Math.abs(rel.getX())>3 || Math.abs(rel.getY())>3 || Math.abs(rel.getZ())>3)
                        throw new AssertionError("outside owned cube");
                    return switch(m.getName()){
                        case "ensureCanWrite" -> mode!=13;
                        case "getBlockState" -> {
                            event(out,"read",rel);
                            yield overlay.getOrDefault(at,original(rel,mode));
                        }
                        case "setBlock" -> {
                            if(!((BlockState)a[1]).is(Blocks.ANCIENT_DEBRIS)||!a[2].equals(2)
                                || overlay.put(at,(BlockState)a[1])!=null) throw new AssertionError("unexpected debris edit");
                            event(out,"write",rel);
                            yield true;
                        }
                        default -> throw new AssertionError(m.getName());
                    };
                });
                var rng=new LegacyRandomSource(testcase[0]);
                boolean success=feature.place(level,null,rng,origin);
                out.printf("end %b %d %016x%n",success,overlay.size(),rng.nextLong());
            }
        }
    }
    private static BlockState original(BlockPos pos,int mode){
        if(mode>=1 && mode<=6 && pos.equals(BlockPos.ZERO.relative(Direction.values()[mode-1])))
            return (mode%2==0?Blocks.CAVE_AIR:Blocks.AIR).defaultBlockState();
        if(mode==7 && pos.equals(new BlockPos(1,1,0))) return Blocks.AIR.defaultBlockState();
        if(mode==8 && pos.equals(new BlockPos(0,-1,0))) return Blocks.LAVA.defaultBlockState();
        if(mode==9 && pos.equals(BlockPos.ZERO)) return Blocks.SOUL_SAND.defaultBlockState();
        if(mode==10) return Blocks.BASALT.defaultBlockState();
        if(mode==11) return Blocks.BLACKSTONE.defaultBlockState();
        if(mode==12 && pos.equals(BlockPos.ZERO.above())) return Blocks.VOID_AIR.defaultBlockState();
        return Blocks.NETHERRACK.defaultBlockState();
    }
    private static void event(java.io.PrintStream out,String event,BlockPos at){
        out.printf("%s %d %d %d%n",event,at.getX(),at.getY(),at.getZ());
    }
}
