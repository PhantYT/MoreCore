import java.util.HexFormat;
import java.util.Scanner;
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.LiquidBlock;
import net.minecraft.world.level.levelgen.Aquifer;
import net.minecraft.world.level.levelgen.DensityFunction;
import net.minecraft.world.level.levelgen.DensityFunctions;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseChunk;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.blending.Blender;

// Mapped 1.21.11 registry-only. Actual base columns and real NoiseChunk; no surfaces/world writes.
public class WorldgenNetherBaseSlabProbe {
    static class TestChunk extends NoiseChunk {
        TestChunk(RandomState state,int x,int z,NoiseGeneratorSettings settings,DensityFunctions.BeardifierOrMarker marker) {
            super(4,state,x,z,settings.noiseSettings(),marker,settings,
                (a,b,c)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
        }
        DensityFunction scoped(DensityFunction d) {
            return d.mapAll(this::wrap);
        }
    }
    static int index(int x,int y,int z) { return (y*16+z)*16+x; }

    public static void main(String[] args) throws Exception {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries=VanillaRegistries.createLookup();
        var preset=NoiseGeneratorSettings.NETHER;
        var settings=registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(preset);
        var selector=ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.withDefaultNamespace("nether"));
        var source=MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(selector));
        var generator=new NoiseBasedChunkGenerator(source,settings);
        var height=LevelHeightAccessor.create(0,128);
        var marker=(DensityFunctions.BeardifierOrMarker)Class.forName(
            "net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];
        var hex=HexFormat.of();
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                long seed=Long.parseLong(cell[1]);
                int cx=Integer.parseInt(cell[2]), cz=Integer.parseInt(cell[3]);
                int x0=Math.multiplyExact(cx,16), z0=Math.multiplyExact(cz,16);
                var state=RandomState.create(registries,preset,seed);
                var materials=new byte[32768];
                var values=new long[32768];
                for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
                    var column=generator.getBaseColumn(x0+x,z0+z,height,state);
                    for(int y=0;y<128;y++) {
                        var block=column.getBlock(y);
                        byte code;
                        if(block.is(Blocks.NETHERRACK)) code=0;
                        else if(block.is(Blocks.LAVA) && block.getValue(LiquidBlock.LEVEL)==0) code=1;
                        else if(block.is(Blocks.AIR)) code=2;
                        else throw new AssertionError("Unexpected base material "+block);
                        materials[index(x,y,z)]=code;
                    }
                }
                var chunk=new TestChunk(state,x0,z0,settings.value(),marker);
                var density=chunk.scoped(state.router().finalDensity());
                chunk.initializeForFirstCellX();
                for(int ix=0;ix<4;ix++) {
                    chunk.advanceCellX(ix);
                    for(int iy=0;iy<16;iy++) for(int iz=0;iz<4;iz++) {
                        chunk.selectCellYZ(iy,iz);
                        for(int dy=0;dy<8;dy++) {
                            int y=iy*8+dy;
                            chunk.updateForY(y,dy/8.);
                            for(int dx=0;dx<4;dx++) {
                                int x=ix*4+dx;
                                chunk.updateForX(x0+x,dx/4.);
                                for(int dz=0;dz<4;dz++) {
                                    int z=iz*4+dz;
                                    chunk.updateForZ(z0+z,dz/4.);
                                    if(chunk.blockX()!=x0+x || chunk.blockY()!=y || chunk.blockZ()!=z0+z)
                                        throw new AssertionError("Wrong noise context");
                                    double value=density.compute(chunk);
                                    int i=index(x,y,z);
                                    if(materials[i]!=(value>0?0:y<32?1:2)) throw new AssertionError("Wrong base sign");
                                    values[i]=Double.doubleToRawLongBits(value);
                                }
                            }
                        }
                    }
                    chunk.swapSlices();
                }
                chunk.stopInterpolation();
                long hashD=0xcbf29ce484222325L, hashB=0xcbf29ce484222325L;
                int[] counts=new int[3];
                for(int i=0;i<values.length;i++) {
                    hashD=(hashD^values[i])*0x100000001b3L;
                    hashB=(hashB^materials[i])*0x100000001b3L;
                    counts[materials[i]]++;
                }
                out.printf("nether-slab %d %d %d %s %s %d %d %d%n",seed,cx,cz,
                    hex.toHexDigits(hashD),hex.toHexDigits(hashB),counts[0],counts[1],counts[2]);
            }
        }
    }
}
