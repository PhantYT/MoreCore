import java.util.HexFormat;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.levelgen.DensityFunction;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.synth.BlendedNoise;

// Calls only the mapped sampler and registry bootstrap. No server, world or EULA.
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenBlendedNoiseProbe.java \
//   | grep -E '^[0-9a-f]{16} ' | diff -u tools/datagen/worldgen-blended-noise-1.21.11.txt -
public class WorldgenBlendedNoiseProbe {
    private static void word(long bits) {
        System.out.print(" " + HexFormat.of().toHexDigits(bits));
    }
    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        double[][] settings = {{0.25,0.125,80,160,8}, {1,1,80,160,8}, {0.5,0.25,40,120,4}};
        for (long seed : new long[]{0,-1,-123456789012345L}) {
            for (int i = 0; i < settings.length; i++) {
                var r = new LegacyRandomSource(seed);
                var p = settings[i];
                var n = BlendedNoise.createUnseeded(p[0],p[1],p[2],p[3],p[4]).withNewRandom(r);
                System.out.print(HexFormat.of().toHexDigits(seed));
                word(i);
                word(r.nextLong());
                for (int[] pos : new int[][]{
                    {0,0,0}, {-31,-64,16}, {17,63,-29}, {30000000,319,-30000000},
                    {128,-50,512}, {22,0,-13}, {314159,-1,-271828}
                }) word(Double.doubleToRawLongBits(n.compute(new DensityFunction.SinglePointContext(pos[0],pos[1],pos[2]))));
                System.out.println();
            }
        }
    }
}
