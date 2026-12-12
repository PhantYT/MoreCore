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

// Mapped 1.21.11 registry-only. Calls the actual pre-surface base-column and interpolated density.
public class WorldgenNetherBaseColumnProbe {
    static class TestChunk extends NoiseChunk {
        TestChunk(RandomState state,int x,int z,NoiseGeneratorSettings settings,DensityFunctions.BeardifierOrMarker marker) {
            super(4,state,x,z,settings.noiseSettings(),marker,settings,
                (a,b,c)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
        }
        DensityFunction scoped(DensityFunction d) {
            return d.mapAll(this::wrap);
        }
    }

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
                int x=Integer.parseInt(cell[2]), z=Integer.parseInt(cell[3]);
                var state=RandomState.create(registries,preset,seed);
                var column=generator.getBaseColumn(x,z,height,state);
                var chunk=new TestChunk(state,Math.floorDiv(x,16)*16,Math.floorDiv(z,16)*16,settings.value(),marker);
                var density=chunk.scoped(state.router().finalDensity());
                chunk.initializeForFirstCellX();
                int targetCX=Math.floorMod(x,16)/4;
                for (int cx=0;cx<=targetCX;cx++) {
                    chunk.advanceCellX(cx);
                    if (cx<targetCX) chunk.swapSlices();
                }
                var runs=new StringBuilder();
                long hash=0xcbf29ce484222325L;
                char previous='?';
                int length=0;
                for(int y=0;y<128;y++) {
                    chunk.selectCellYZ(y/8,Math.floorMod(z,16)/4);
                    chunk.updateForY(y,Math.floorMod(y,8)/8.);
                    chunk.updateForX(x,Math.floorMod(x,4)/4.);
                    chunk.updateForZ(z,Math.floorMod(z,4)/4.);
                    if(chunk.blockX()!=x || chunk.blockY()!=y || chunk.blockZ()!=z) throw new AssertionError("Wrong noise context");
                    hash=(hash^Double.doubleToRawLongBits(density.compute(chunk)))*0x100000001b3L;
                    var block=column.getBlock(y);
                    char kind;
                    if(block.is(Blocks.NETHERRACK)) kind='N';
                    else if(block.is(Blocks.AIR)) kind='A';
                    else if(block.is(Blocks.LAVA) && block.getValue(LiquidBlock.LEVEL)==0) kind='L';
                    else throw new AssertionError("Unexpected base material "+block);
                    if(kind!=previous && length>0) {
                        runs.append(previous).append(length).append(',');
                        length=0;
                    }
                    previous=kind;
                    length++;
                }
                runs.append(previous).append(length);
                chunk.stopInterpolation();
                out.printf("nether-column %d %d %d %s %s%n",seed,x,z,hex.toHexDigits(hash),runs);
            }
        }
    }
}
