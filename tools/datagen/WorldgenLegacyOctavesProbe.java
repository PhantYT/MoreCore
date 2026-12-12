import java.util.Arrays;
import java.util.HexFormat;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.synth.PerlinNoise;

// Invokes only the mapped Java 1.21.11 sampler classes; does not launch Minecraft.
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenLegacyOctavesProbe.java \
//   | diff -u tools/datagen/worldgen-legacy-octaves-1.21.11.txt -
public class WorldgenLegacyOctavesProbe {
    private static void word(long bits) {
        System.out.print(" " + HexFormat.of().toHexDigits(bits));
    }
    public static void main(String[] args) {
        int[][] layouts = {{0}, {-2,0}, {-3,-1}, {-5,-4,-1,0}, {-7,-6,-5,-4,-3,-2,-1,0}};
        for (long seed : new long[]{0, -1, -123456789012345L}) {
            for (int i = 0; i < layouts.length; i++) {
                var random = new LegacyRandomSource(seed);
                var noise = PerlinNoise.createLegacyForBlendedNoise(random, Arrays.stream(layouts[i]));
                System.out.print(HexFormat.of().toHexDigits(seed));
                word(i);
                word(random.nextLong());
                for (double[] p : new double[][]{
                    {0.0,0.0,0.0}, {-31.25,-64.125,16.75},
                    {30_000_000.5,319.125,-30_000_000.25}, {0x1.0p31,0x1.0p31-1,-0x1.0p31},
                }) word(Double.doubleToRawLongBits(noise.getValue(p[0],p[1],p[2])));
                System.out.println();
            }
        }
    }
}
