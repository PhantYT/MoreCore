import java.util.HexFormat;
import java.util.Scanner;
import net.minecraft.SharedConstants;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.levelgen.DensityFunction;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.synth.NormalNoise;

// Mapped 1.21.11 registry-only. Feed the .txt fixture on stdin and compare ^seeded-climate lines.
public class WorldgenNetherSeededClimateProbe {
    public static void main(String[] args) {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries=VanillaRegistries.createLookup();
        var params=new NormalNoise.NoiseParameters(-7,1.0,1.0);
        var hex=HexFormat.of();
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                long seed=Long.parseLong(cell[1]);
                int x=Integer.parseInt(cell[2]), y=Integer.parseInt(cell[3]), z=Integer.parseInt(cell[4]);
                var state=RandomState.create(registries,NoiseGeneratorSettings.NETHER,seed);
                var a=NormalNoise.createLegacyNetherBiome(new LegacyRandomSource(seed),params);
                var b=NormalNoise.createLegacyNetherBiome(new LegacyRandomSource(seed+1),params);
                var point=new DensityFunction.SinglePointContext(Math.multiplyExact(x,4),Math.multiplyExact(y,4),Math.multiplyExact(z,4));
                double temp=state.router().temperature().compute(point), humid=state.router().vegetation().compute(point);
                long tempBits=Double.doubleToRawLongBits(temp), humidBits=Double.doubleToRawLongBits(humid);
                var climate=state.sampler().sample(x,y,z);
                if (tempBits!=Double.doubleToRawLongBits(a.getValue(x,0,z)) ||
                    humidBits!=Double.doubleToRawLongBits(b.getValue(x,0,z)) ||
                    climate.continentalness()!=0 || climate.erosion()!=0 || climate.depth()!=0 || climate.weirdness()!=0) {
                    throw new AssertionError("Unexpected seeded registry routing");
                }
                out.printf("seeded-climate %d %d %d %d %d %d %s %s%n",seed,x,y,z,climate.temperature(),
                    climate.humidity(),hex.toHexDigits(tempBits),hex.toHexDigits(humidBits));
            }
        }
    }
}
