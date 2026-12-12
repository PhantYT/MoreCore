import java.util.HexFormat;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.synth.ImprovedNoise;

// Only invokes the mapped 1.21.11 sampler and RNG classes, without starting Minecraft.
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenLegacyRandomProbe.java \
//   | diff -u tools/datagen/worldgen-legacy-random-1.21.11.txt -
public class WorldgenLegacyRandomProbe {
    private static void word(long bits) {
        System.out.print(" " + HexFormat.of().toHexDigits(bits));
    }
    private static LegacyRandomSource row(String kind, long seed) {
        System.out.print(kind);
        word(seed);
        return new LegacyRandomSource(seed);
    }
    public static void main(String[] args) {
        for (long seed : new long[]{0, 1, -1, Long.MIN_VALUE, Long.MAX_VALUE, 1L << 48, -123456789012345L}) {
            var random = row("stream", seed);
            for (int i = 0; i < 6; i++) word(random.nextLong());
            System.out.println();
            random = row("mixed", seed);
            for (int bound : new int[]{1, 16, 255, 17, 1073741825, 1073741825, Integer.MAX_VALUE}) {
                word(random.nextInt(bound));
            }
            word(Float.floatToRawIntBits(random.nextFloat()));
            word(Double.doubleToRawLongBits(random.nextDouble()));
            word(random.nextLong());
            System.out.println();
            random = row("noise", seed);
            var noise = new ImprovedNoise(random);
            word(random.nextLong());
            for (double[] p : new double[][]{
                {0, 0, 0}, {-31.25, -64.125, 16.75}, {4.25, -9.75, 0.125},
                {30_000_000.5, 319.125, -30_000_000.25}, {0x1.0p-20, -0.5, -12.125}
            }) {
                word(Double.doubleToRawLongBits(noise.noise(p[0], p[1], p[2])));
            }
            System.out.println();
        }
    }
}
