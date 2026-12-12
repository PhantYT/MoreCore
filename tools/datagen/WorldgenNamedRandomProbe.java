import java.util.HexFormat;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;

// Only calls random-source classes. From the repository root:
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenNamedRandomProbe.java \
//   | diff -u tools/datagen/worldgen-named-random-1.21.11.txt -
public class WorldgenNamedRandomProbe {
    private static void word(long bits) {
        System.out.print(" " + HexFormat.of().toHexDigits(bits));
    }

    public static void main(String[] args) {
        for (long seed : new long[]{0, -1, Long.MIN_VALUE, Long.MAX_VALUE, -123456789012345L}) {
            var random = new XoroshiroRandomSource(seed);
            var positions = random.forkPositional();
            System.out.print(HexFormat.of().toHexDigits(seed));
            for (String name : new String[]{
                "", "octave_-15", "octave_-1", "octave_0", "octave_1", "minecraft:temperature",
                "octave_-15", "OCTAVE_-15", "\u00e9", "e\u0301", "\u96ea\ud83c\udf31"
            }) {
                var named = positions.fromHashOf(name);
                word(named.nextLong());
                word(named.nextLong());
            }
            word(random.nextLong());
            System.out.println();
        }
    }
}
