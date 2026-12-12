import java.util.Scanner;
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.levelgen.Heightmap;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;

// Mapped 1.21.11 registry-only. Compare real pre-surface base heights and clipped columns in memory.
public class WorldgenNetherBaseHeightProbe {
    public static void main(String[] args) {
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
        var full=LevelHeightAccessor.create(0,128);
        var types=new Heightmap.Types[]{Heightmap.Types.WORLD_SURFACE,Heightmap.Types.MOTION_BLOCKING,
            Heightmap.Types.MOTION_BLOCKING_NO_LEAVES,Heightmap.Types.OCEAN_FLOOR};
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                long seed=Long.parseLong(cell[1]);
                int localX=Integer.parseInt(cell[2]), localZ=Integer.parseInt(cell[3]), top=Integer.parseInt(cell[4]);
                int x=-48+localX,z=48+localZ;
                var state=RandomState.create(registries,preset,seed);
                var height=LevelHeightAccessor.create(0,top);
                var column=generator.getBaseColumn(x,z,full,state);
                var clipped=generator.getBaseColumn(x,z,height,state);
                for(int y=0;y<top;y++) if (column.getBlock(y)!=clipped.getBlock(y)) throw new AssertionError("Wrong clipped prefix");
                var row=new StringBuilder("nether-height "+seed+" "+localX+" "+localZ+" "+top);
                for(var type:types) {
                    int result=generator.getBaseHeight(x,z,type,height,state);
                    int scan=top;
                    while(scan>0 && !type.isOpaque().test(column.getBlock(scan-1))) scan--;
                    if(scan!=result) throw new AssertionError("Wrong base height "+type);
                    row.append(' ').append(result);
                }
                out.println(row);
            }
        }
    }
}
