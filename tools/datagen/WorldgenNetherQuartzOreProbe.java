// Actual Java 1.21.11 OreFeature on bounded in-memory ProtoChunks.
import com.mojang.serialization.Lifecycle;
import java.lang.reflect.Proxy;
import java.util.*;
import net.minecraft.SharedConstants;
import net.minecraft.core.*;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.*;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.*;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.*;
import net.minecraft.world.level.levelgen.Heightmap;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.feature.configurations.OreConfiguration;

class WorldgenNetherQuartzOreProbe {
    public static void main(String[] args) {
        var out=System.out;
        var err=System.err;
        try {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var regs=VanillaRegistries.createLookup();
        var biomes=new MappedRegistry<Biome>(Registries.BIOME,Lifecycle.stable());
        regs.lookupOrThrow(Registries.BIOME).listElements().forEach(b->biomes.register(b.key(),b.value(),RegistrationInfo.BUILT_IN));
        var factory=PalettedContainerFactory.create(new RegistryAccess.ImmutableRegistryAccess(List.of(biomes.freeze())));
        var key=ResourceKey.create(Registries.CONFIGURED_FEATURE,Identifier.withDefaultNamespace("ore_quartz"));
        var ore=regs.lookupOrThrow(Registries.CONFIGURED_FEATURE).getOrThrow(key).value();
        var config=(OreConfiguration)ore.config();
        if(config.size!=14 || config.discardChanceOnAirExposure!=0 || config.targetStates.size()!=1)
            throw new AssertionError("different native quartz config");
        for(long[] row:new long[][]{{0,15,32,-16,0},{-1,-16,70,15,1},{9,0,24,0,2},
                {992,-1,1,-1,3},{17,-30,127,-17,0},{Long.MIN_VALUE,15,26,-16,1},{5,0,40,0,4}}) {
            var origin=new BlockPos((int)row[1],(int)row[2],(int)row[3]);
            int mode=(int)row[4];
            var visited=new LinkedHashMap<BlockPos,Boolean>();
            var chunks=new HashMap<ChunkPos,ProtoChunk>();
            var height=LevelHeightAccessor.create(0,128);
            var reads=new ArrayList<String>();
            var entry=new boolean[1];
            var level=(WorldGenLevel)Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                new Class<?>[]{WorldGenLevel.class},(p,m,a)->switch(m.getName()){
                    case "getHeight" -> {
                        if(a[0]!=Heightmap.Types.OCEAN_FLOOR_WG) throw new AssertionError("wrong heightmap");
                        int x=(int)a[1],z=(int)a[2];
                        reads.add(x+","+z);
                        yield mode==2 || (mode==1 && reads.size()<4) ? 0 : 128;
                    }
                    case "isOutsideBuildHeight" -> height.isOutsideBuildHeight((int)a[0]);
                    case "getSectionIndex" -> height.getSectionIndex((int)a[0]);
                    case "getSectionsCount" -> height.getSectionsCount();
                    case "ensureCanWrite" -> {
                        var at=((BlockPos)a[0]).immutable();
                        if(!(a[0] instanceof BlockPos.MutableBlockPos)) {
                            if(!at.equals(origin)) throw new AssertionError("entry origin");
                            yield entry[0]=mode!=4;
                        }
                        boolean allowed=mode!=1 || Math.floorMod(at.getX()+at.getY()+at.getZ(),7)!=0;
                        if(visited.putIfAbsent(at,allowed)!=null) throw new AssertionError("duplicate candidate");
                        yield allowed;
                    }
                    case "getChunk" -> chunks.computeIfAbsent(new ChunkPos((int)a[0],(int)a[1]),cp->{
                        if(Math.abs(cp.x-origin.getX()/16)>2 || Math.abs(cp.z-origin.getZ()/16)>2)
                            throw new AssertionError("outside scratch extent");
                        var c=new ProtoChunk(cp,UpgradeData.EMPTY,height,factory,null);
                        for(int y=Math.max(0,origin.getY()-10);y<=Math.min(127,origin.getY()+10);y++)
                            for(int x=cp.getMinBlockX();x<cp.getMinBlockX()+16;x++)
                                for(int z=cp.getMinBlockZ();z<cp.getMinBlockZ()+16;z++) {
                                    var at=new BlockPos(x,y,z);
                                    c.setBlockState(at,original(at,mode));
                                }
                        return c;
                    });
                    default -> throw new AssertionError(m.getName());
                });
            var rng=new LegacyRandomSource(row[0]);
            boolean grew=ore.place(level,null,rng,origin);
            out.printf("case %d %d %d %d %d %b %016x%n",row[0],origin.getX(),origin.getY(),origin.getZ(),mode,grew,rng.nextLong());
            out.printf("entry %b%n",entry[0]);
            if(reads.isEmpty()) out.println("height 0 - -");
            else out.printf("height %d %s %s%n",reads.size(),reads.getFirst(),reads.getLast());
            int writes=0;
            for(var visit:visited.entrySet()) {
                var at=visit.getKey();
                var cp=new ChunkPos(Math.floorDiv(at.getX(),16),Math.floorDiv(at.getZ(),16));
                boolean changed=chunks.containsKey(cp) && chunks.get(cp).getBlockState(at).is(Blocks.NETHER_QUARTZ_ORE);
                if(changed && (!visit.getValue() || !original(at,mode).is(Blocks.NETHERRACK))) throw new AssertionError("unexpected replacement");
                if(changed) writes++;
                out.printf("cell %d %d %d %b %b%n",at.getX(),at.getY(),at.getZ(),visit.getValue(),changed);
            }
            if(grew!=(writes>0)) throw new AssertionError("native result mismatch");
            out.printf("writes %d%n",writes);
        }
        } catch(Throwable t) {t.printStackTrace(err); throw t;}
    }
    private static BlockState original(BlockPos p,int mode) {
        if(mode!=1) return Blocks.NETHERRACK.defaultBlockState();
        return switch(Math.floorMod(p.getX()*17+p.getY()*71+p.getZ()*29,7)) {
            case 0 -> Blocks.AIR.defaultBlockState();
            case 1 -> Blocks.BASALT.defaultBlockState();
            default -> Blocks.NETHERRACK.defaultBlockState();
        };
    }
}
