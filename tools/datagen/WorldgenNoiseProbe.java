import java.util.HexFormat;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;
import net.minecraft.world.level.levelgen.synth.ImprovedNoise;

// Only instantiates and calls the random source and sampler. Does not launch Minecraft.
// From repo root, with the Mojang-name-mapped 1.21.11 jar and its runtime libraries:
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenNoiseProbe.java \
//   | diff -u tools/datagen/worldgen-noise-1.21.11.txt -
public class WorldgenNoiseProbe {
    private static void word(long bits) {
        System.out.print(" " + HexFormat.of().toHexDigits(bits));
    }

    public static void main(String[] args) {
        for (long seed : new long[]{0, 1, -1, Long.MIN_VALUE, Long.MAX_VALUE, -123456789012345L}) {
            var random = new XoroshiroRandomSource(seed);
            var noise = new ImprovedNoise(random);
            System.out.print(HexFormat.of().toHexDigits(seed));
            word(random.nextLong());
            for (double[] p : new double[][]{
                {0, 0, 0}, {-31.25, -64.125, 16.75}, {4.25, -9.75, 0.125},
                {30_000_000.5, 319.125, -30_000_000.25}, {0x1.0p-20, -0.5, -12.125},
                {-256.25, 16.25, -128.75}, {-0.25, 16.25, -128.75},
                {-noise.xo, -noise.yo, -noise.zo},
                {-noise.xo - 0x1.0p-32, -noise.yo, -noise.zo},
                {-noise.xo + 0x1.0p-32, -noise.yo, -noise.zo}
            }) {
                word(Double.doubleToRawLongBits(noise.noise(p[0], p[1], p[2])));
            }
            System.out.println();
        }
    }
}
