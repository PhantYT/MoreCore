import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.core.Holder;
import net.minecraft.core.IdMapper;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.biome.Biomes;
import net.minecraft.world.level.biome.Climate;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.biome.MultiNoiseBiomeSourceParameterList;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.chunk.LevelChunkSection;
import net.minecraft.world.level.chunk.PalettedContainer;
import net.minecraft.world.level.chunk.Strategy;
import net.minecraft.world.level.levelgen.DensityFunction;

// Mapped 1.21.11 registry/source only. Synthetic temperature/humidity, not vanilla terrain.
public class WorldgenNetherPaletteProbe {
    static DensityFunction axis(int i) {
        return (DensityFunction) Proxy.newProxyInstance(DensityFunction.class.getClassLoader(),
            new Class<?>[]{DensityFunction.class}, (proxy,m,args)->{
                if (!m.getName().equals("compute")) throw new AssertionError(m.getName());
                var p=(DensityFunction.FunctionContext)args[0];
                int x=Math.floorDiv(p.blockX(),4),y=Math.floorDiv(p.blockY(),4),z=Math.floorDiv(p.blockZ(),4);
                int label=Math.floorMod(x+2*y+3*z,5);
                return switch(i) {
                    case 0 -> label==2 ? .9 : label==4 ? -.9 : 0.;
                    case 1 -> label==1 ? -.8 : label==3 ? .8 : 0.;
                    default -> 0.;
                };
            });
    }
    public static void main(String[] args) {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries=VanillaRegistries.createLookup();
        var biomes=registries.lookupOrThrow(Registries.BIOME);
        var mapper=new IdMapper<Holder<Biome>>();
        biomes.listElements().forEach(mapper::add);
        var key=ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,
            MultiNoiseBiomeSourceParameterList.Preset.NETHER.id());
        var source=MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(key));
        var sampler=new Climate.Sampler(axis(0),axis(1),axis(2),axis(3),axis(4),axis(5),List.of());
        var keys=List.of(Biomes.NETHER_WASTES,Biomes.SOUL_SAND_VALLEY,Biomes.CRIMSON_FOREST,Biomes.WARPED_FOREST,Biomes.BASALT_DELTAS);
        var biomeStrategy=Strategy.createForBiomes(mapper);
        for (int sy=0;sy<2;sy++) {
            var s=new LevelChunkSection(
                new PalettedContainer<>(Blocks.AIR.defaultBlockState(),Strategy.createForBlockStates(Block.BLOCK_STATE_REGISTRY)),
                new PalettedContainer<>(biomes.getOrThrow(Biomes.NETHER_WASTES),biomeStrategy));
            var trace=new ArrayList<String>();
            s.fillBiomesFromNoise((x,y,z,ctx)->{
                trace.add(x+","+y+","+z);
                return source.getNoiseBiome(x,y,z,ctx);
            },sampler,-8,sy*4,12);
            var expected=new ArrayList<String>();
            for(int x=0;x<4;x++) for(int y=0;y<4;y++) for(int z=0;z<4;z++)
                expected.add((-8+x)+","+(sy*4+y)+","+(12+z));
            if (!trace.equals(expected)) throw new AssertionError("Unexpected callback order");
            var palette=new StringBuilder();
            for(int y=0;y<4;y++) for(int z=0;z<4;z++) for(int x=0;x<4;x++) {
                int index=keys.indexOf(s.getNoiseBiome(x,y,z).unwrapKey().orElseThrow());
                if(index<0) throw new AssertionError("Not a Nether preset biome");
                palette.append(index);
            }
            out.println("palette "+(sy*4)+" "+palette);
            var packed=s.getBiomes().pack(biomeStrategy);
            var row=new StringBuilder("packed "+sy+" "+packed.bitsPerEntry());
            packed.paletteEntries().forEach(h->row.append(' ').append(h.unwrapKey().orElseThrow().identifier()));
            packed.storage().orElseThrow().forEach(word->row.append(' ').append(HexFormat.of().toHexDigits(word)));
            out.println(row);
        }
    }
}
