import java.util.HexFormat;
import it.unimi.dsi.fastutil.doubles.DoubleArrayList;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;
import net.minecraft.world.level.levelgen.synth.NormalNoise;

// Only the mapped 1.21.11 sampler and its libraries, no Minecraft launch:
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenNormalNoiseProbe.java \
//   | diff -u tools/datagen/worldgen-normal-noise-1.21.11.txt -
public class WorldgenNormalNoiseProbe {
    private static void word(long bits) {
        System.out.print(" " + HexFormat.of().toHexDigits(bits));
    }

    public static void main(String[] args) {
        double[][] layouts = {{1.0}, {0.0, 0.75, 0.0, 1.0, 0.0}, {-0.25, 0.0, 0.5}, {0.0, 1.0, 0.0, 0.0}};
        int[] first = {-7, -5, -2, 0};
        for (long seed : new long[]{0, -1, Long.MIN_VALUE, Long.MAX_VALUE}) {
            for (int layout = 0; layout < layouts.length; layout++) {
                var random = new XoroshiroRandomSource(seed);
                var noise = NormalNoise.create(random, new NormalNoise.NoiseParameters(first[layout], new DoubleArrayList(layouts[layout])));
                System.out.print(HexFormat.of().toHexDigits(seed));
                word(layout);
                word(random.nextLong());
                for (double[] p : new double[][]{
                    {0.0, 0.0, 0.0}, {-31.25, -64.125, 16.75}, {4.25, -9.75, 0.125},
                    {-2.25, 9.0, -16.5}, {30_000_000.5, 319.125, -30_000_000.25},
                    {0x1.0p31, 0x1.0p31 - 1.0, -0x1.0p31},
                    {0x1.0p31 + 1.0, 0x1.0p31, -0x1.0p31 - 1.0}
                }) {
                    word(Double.doubleToRawLongBits(noise.getValue(p[0], p[1], p[2])));
                }
                System.out.println();
            }
        }
    }
}
