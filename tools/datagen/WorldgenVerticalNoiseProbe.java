import java.util.HexFormat;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;
import net.minecraft.world.level.levelgen.synth.ImprovedNoise;

// Direct sampler only, no Minecraft launch. From the repository root:
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenVerticalNoiseProbe.java \
//   | diff -u tools/datagen/worldgen-vertical-noise-1.21.11.txt -
public class WorldgenVerticalNoiseProbe {
    @SuppressWarnings("deprecation") // Legacy vertical sampling used by the generation model.
    public static void main(String[] args) {
        for (long seed : new long[]{0, -1, Long.MIN_VALUE, Long.MAX_VALUE}) {
            var noise = new ImprovedNoise(new XoroshiroRandomSource(seed));
            System.out.print(HexFormat.of().toHexDigits(seed));
            for (double[] test : new double[][]{
                {0.0, 0, -1}, {0.25, 0.125, -1}, {0.875, 0.25, 0.125},
                {0.875, 0.25, 0.875}, {0.875, 0.25, 1.0}, {-0.125, 0.25, 0.5},
                {0.4 - 0x1.0p-28, 0.2, -1.0}, {0.4 - 0x1.0p-23, 0.2, -1.0},
                {-16.5, 0.25, 0.25}, {0.95, 4.0, -1.0}, {0.625, 0.25, 0}
            }) {
                double y = -noise.yo + test[0];
                long bits = Double.doubleToRawLongBits(noise.noise(-31.25, y, 16.75, test[1], test[2]));
                System.out.print(" " + HexFormat.of().toHexDigits(bits));
            }
            System.out.println();
        }
    }
}
