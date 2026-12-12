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
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;

// Mapped 1.21.11 registry-only. Calls the real pre-surface base-column selector; no worlds written.
// Density bits passed through in this fixture are checked separately by WorldgenNetherFinalDensityProbe.
public class WorldgenNetherBaseMaterialProbe {
    public static void main(String[] args) {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries=VanillaRegistries.createLookup();
        var preset=NoiseGeneratorSettings.NETHER;
        var settings=registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(preset);
        var key=ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.withDefaultNamespace("nether"));
        var source=MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(key));
        var generator=new NoiseBasedChunkGenerator(source,settings);
        var height=LevelHeightAccessor.create(0,128);
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                long seed=Long.parseLong(cell[1]);
                int x=Integer.parseInt(cell[2]), y=Integer.parseInt(cell[3]), z=Integer.parseInt(cell[4]);
                var state=RandomState.create(registries,preset,seed);
                var block=generator.getBaseColumn(x,z,height,state).getBlock(y);
                String material;
                if(block.is(Blocks.NETHERRACK)) material="netherrack";
                else if(block.is(Blocks.AIR)) material="air";
                else if(block.is(Blocks.LAVA) && block.getValue(LiquidBlock.LEVEL)==0) material="lava[level=0]";
                else throw new AssertionError("Unexpected base material "+block);
                out.printf("nether-material %d %d %d %d %s %s%n",seed,x,y,z,cell[5],material);
            }
        }
    }
}
