// Actual Java 1.21.11 configured Nether springs on a seven-cell owned fixture.
import java.lang.reflect.Proxy;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.LiquidBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.material.Fluids;

class WorldgenNetherLavaSpringProbe {
    public static void main(String[] args) {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registry=VanillaRegistries.createLookup().lookupOrThrow(Registries.CONFIGURED_FEATURE);
        var origin=new BlockPos(-16,40,15);
        var positions=List.of(origin,origin.above(),origin.below(),origin.west(),origin.east(),origin.north(),origin.south());
        var blocks=List.of(Blocks.NETHERRACK,Blocks.AIR,Blocks.CAVE_AIR,Blocks.SOUL_SAND,
            Blocks.GRAVEL,Blocks.MAGMA_BLOCK,Blocks.BLACKSTONE,Blocks.BASALT,Blocks.LAVA);
        for(String name:List.of("spring_nether_open","spring_nether_closed","spring_lava_nether")) {
            var key=ResourceKey.create(Registries.CONFIGURED_FEATURE,Identifier.parse("minecraft:"+name));
            var feature=registry.getOrThrow(key).value();
            for(String pattern:List.of("0000000","1001000","2002000","0000001","0010000","0001001","0101000",
                    "8001000","0031456","0301456","0037456","4001000","0036456","0007000")) {
                var events=new StringBuilder();
                var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                    new Class<?>[]{WorldGenLevel.class},(p,m,a)-> {
                    var at=(BlockPos)a[0]; int i=positions.indexOf(at);
                    if(i<0) throw new AssertionError("outside spring fixture");
                    var original=blocks.get(pattern.charAt(i)-'0').defaultBlockState();
                    return switch(m.getName()) {
                        case "ensureCanWrite" -> true;
                        case "getBlockState" -> original;
                        case "isEmptyBlock" -> original.isAir();
                        case "setBlock" -> {
                            if(i!=0 || !((BlockState)a[1]).is(Blocks.LAVA) || !a[2].equals(2))
                                throw new AssertionError("unexpected spring placement");
                            events.append(" lava:").append(((BlockState)a[1]).getValue(LiquidBlock.LEVEL));
                            yield true;
                        }
                        case "scheduleTick" -> {
                            if(i!=0 || a[1]!=Fluids.LAVA || !a[2].equals(0))
                                throw new AssertionError("unexpected spring tick "+a[1]+" "+a[2]);
                            events.append(" lava_tick:0");
                            yield null;
                        }
                        default -> throw new AssertionError(m.getName());
                    };
                });
                var random=new LegacyRandomSource(977);
                boolean placed=feature.place(level,null,random,origin);
                if(random.nextLong()!=new LegacyRandomSource(977).nextLong()) throw new AssertionError("spring consumed RNG");
                out.printf("%s %s %s%s%n",name,pattern,placed,events);
            }
        }
    }
}
