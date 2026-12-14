// Calls the real Java 1.21.11 GlowstoneFeature against a bounded owned in-memory level fixture.
import java.lang.reflect.Proxy;
import java.util.*;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.feature.FeaturePlaceContext;
import net.minecraft.world.level.levelgen.feature.GlowstoneFeature;
import net.minecraft.world.level.levelgen.feature.configurations.NoneFeatureConfiguration;
class WorldgenNetherGlowstoneProbe {
    public static void main(String[] args) {
        var out=System.out;
        SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
        var feature=new GlowstoneFeature(NoneFeatureConfiguration.CODEC);
        var supports=List.of(Blocks.NETHERRACK,Blocks.BASALT,Blocks.BLACKSTONE,Blocks.STONE,Blocks.NETHERRACK);
        for(int mode=0;mode<5;mode++){
            long seed=mode==1 ? -1 : mode==2 ? Long.MIN_VALUE : 0;
            var origin=new BlockPos(mode==1 ? -1 : 15,70,-16);
            var blocks=new HashMap<BlockPos,BlockState>();
            var writes=new ArrayList<BlockPos>();
            blocks.put(origin.above(),supports.get(mode).defaultBlockState());
            blocks.put(origin.offset(0,-1,0),Blocks.BLACKSTONE.defaultBlockState());
            blocks.put(origin.offset(2,-2,0),Blocks.GLOWSTONE.defaultBlockState());
            if(mode==4) blocks.put(origin,Blocks.LAVA.defaultBlockState());
            var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),new Class<?>[]{WorldGenLevel.class},(p,m,a)-> {
                var pos=(BlockPos)a[0];
                if(Math.abs(pos.getX()-origin.getX())>8 || Math.abs(pos.getZ()-origin.getZ())>8
                    || pos.getY()<58 || pos.getY()>71) throw new AssertionError("unexpected extent");
                var state=blocks.getOrDefault(pos,Blocks.CAVE_AIR.defaultBlockState());
                return switch(m.getName()){
                    case "isEmptyBlock" -> state.isAir();
                    case "getBlockState" -> state;
                    case "setBlock" -> {
                        if(!state.isAir() || !((BlockState)a[1]).is(Blocks.GLOWSTONE)) throw new AssertionError("unexpected write");
                        writes.add(pos.immutable()); blocks.put(pos.immutable(),(BlockState)a[1]); yield true;
                    }
                    default -> throw new AssertionError(m.getName());
                };
            });
            var random=new LegacyRandomSource(seed);
            boolean ok=feature.place(new FeaturePlaceContext<>(Optional.empty(),level,null,random,origin,NoneFeatureConfiguration.INSTANCE));
            out.printf("%d %s %016x",mode,ok,random.nextLong());
            for(var pos:writes) out.printf(" %d,%d,%d",pos.getX(),pos.getY(),pos.getZ());
            out.println();
        }
    }
}
