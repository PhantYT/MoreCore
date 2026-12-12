import java.util.HexFormat;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;

// Run only these random-source classes; this does not bootstrap or start Minecraft.
// With Java 21+ and a Mojang-name-mapped 1.21.11 jar plus its libraries, from the repo root:
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenRandomProbe.java \
//   | diff -u tools/datagen/worldgen-random-1.21.11.txt -
public class WorldgenRandomProbe {
    private static void word(long bits) {
        System.out.print(" " + HexFormat.of().toHexDigits(bits));
    }

    public static void main(String[] args) {
        for (long seed : new long[]{0, 1, -1, Long.MIN_VALUE, Long.MAX_VALUE, -123456789012345L}) {
            System.out.print("stream");
            word(seed);
            var random = new XoroshiroRandomSource(seed);
            for (int i = 0; i < 6; i++) word(random.nextLong());
            System.out.println();

            System.out.print("mixed");
            word(seed);
            random = new XoroshiroRandomSource(seed);
            for (int bound : new int[]{1, 16, 255, 17, 1073741825, 1073741825, Integer.MAX_VALUE}) {
                word(random.nextInt(bound));
            }
            word(Float.floatToRawIntBits(random.nextFloat()));
            word(Double.doubleToRawLongBits(random.nextDouble()));
            word(random.nextLong());
            System.out.println();

            System.out.print("pos");
            word(seed);
            random = new XoroshiroRandomSource(seed);
            var positional = random.forkPositional();
            for (int[] p : new int[][]{{0, 0, 0}, {-31, -64, 16}, {30_000_000, 319, -30_000_000},
                    {Integer.MIN_VALUE, 0, Integer.MAX_VALUE}, {-31, -64, 16}}) {
                word(positional.at(p[0], p[1], p[2]).nextLong());
            }
            word(random.nextLong());
            System.out.println();
        }
    }
}
