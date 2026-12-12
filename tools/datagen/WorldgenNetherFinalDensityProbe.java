import java.util.HexFormat;
import java.util.Scanner;
import net.minecraft.SharedConstants;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.levelgen.Aquifer;
import net.minecraft.world.level.levelgen.DensityFunction;
import net.minecraft.world.level.levelgen.DensityFunctions;
import net.minecraft.world.level.levelgen.NoiseChunk;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.blending.Blender;

// Mapped 1.21.11 registry-only. Exercise the real cell interpolator without generating a world.
public class WorldgenNetherFinalDensityProbe {
    static class TestChunk extends NoiseChunk {
        TestChunk(RandomState state,int x,int z,NoiseGeneratorSettings settings,
                  DensityFunctions.BeardifierOrMarker marker) {
            super(4,state,x,z,settings.noiseSettings(),marker,settings,
                (a,b,c)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
        }
        DensityFunction scoped(DensityFunction d) {
            // Call mapAll: wrapping only the root does not activate the interpolation markers.
            return d.mapAll(this::wrap);
        }
    }
    public static void main(String[] args) throws Exception {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries=VanillaRegistries.createLookup();
        var settingKey=NoiseGeneratorSettings.NETHER;
        var settings=registries.lookupOrThrow(net.minecraft.core.registries.Registries.NOISE_SETTINGS)
            .getOrThrow(settingKey).value();
        var marker=(DensityFunctions.BeardifierOrMarker)Class.forName(
            "net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];
        var hex=HexFormat.of();
        int rawDifferent=0;
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                long seed=Long.parseLong(cell[1]);
                int x=Integer.parseInt(cell[2]), y=Integer.parseInt(cell[3]), z=Integer.parseInt(cell[4]);
                var state=RandomState.create(registries,settingKey,seed);
                var raw=state.router().finalDensity();
                var chunk=new TestChunk(state,Math.floorDiv(x,16)*16,Math.floorDiv(z,16)*16,settings,marker);
                var density=chunk.scoped(raw);
                chunk.initializeForFirstCellX();
                int targetCX=Math.floorMod(x,16)/4;
                for(int cx=0;cx<=targetCX;cx++) {
                    chunk.advanceCellX(cx);
                    if (cx<targetCX) chunk.swapSlices();
                }
                chunk.selectCellYZ(y/8,Math.floorMod(z,16)/4);
                chunk.updateForY(y,Math.floorMod(y,8)/8.);
                chunk.updateForX(x,Math.floorMod(x,4)/4.);
                chunk.updateForZ(z,Math.floorMod(z,4)/4.);
                if(chunk.blockX()!=x || chunk.blockY()!=y || chunk.blockZ()!=z) throw new AssertionError("Wrong noise context");
                long bits=Double.doubleToRawLongBits(density.compute(chunk));
                if(bits!=Double.doubleToRawLongBits(raw.compute(new DensityFunction.SinglePointContext(x,y,z)))) rawDifferent++;
                out.printf("nether-final %d %d %d %d %s%n",seed,x,y,z,hex.toHexDigits(bits));
                chunk.stopInterpolation();
            }
        }
        if(rawDifferent==0) throw new AssertionError("The test did not exercise interpolation");
    }
}
