import java.util.HexFormat;
import it.unimi.dsi.fastutil.doubles.DoubleArrayList;
import net.minecraft.SharedConstants;
import net.minecraft.core.Holder;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.levelgen.DensityFunction;
import net.minecraft.world.level.levelgen.DensityFunctions;
import net.minecraft.world.level.levelgen.XoroshiroRandomSource;
import net.minecraft.world.level.levelgen.synth.NormalNoise;

// Registry bootstrap only, with mapped Java 1.21.11 classes; no game server.
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenShiftedNoiseProbe.java \
//   | grep -E '^shift ' | diff -u tools/datagen/worldgen-shifted-noise-1.21.11.txt -
public class WorldgenShiftedNoiseProbe {
    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var params = new NormalNoise.NoiseParameters(-5, new DoubleArrayList(new double[]{0, .75, 0, 1, 0}));
        var hex = HexFormat.of();
        double[][] layouts = {{.25, -2, 3.75, .125, -.875}, {.0734375, .3, .95, -.2625, -4}};
        int[][] samples = {{0,0,0},{-1,-65,1},{-19,-64,21},{387,-11,-71},{-31,63,16},{17,320,-29},
            {30_000_000,319,-30_000_000},{Integer.MIN_VALUE,Integer.MIN_VALUE,Integer.MAX_VALUE},
            {Integer.MAX_VALUE,Integer.MAX_VALUE,Integer.MIN_VALUE}};
        for (long seed : new long[]{0, -1}) {
            var noise = NormalNoise.create(new XoroshiroRandomSource(seed), params);
            for (int i = 0; i < layouts.length; i++) {
                var layout = layouts[i];
                var sx = DensityFunctions.yClampedGradient(-64, 320, layout[1], layout[2]);
                var sz = DensityFunctions.yClampedGradient(-64, 320, layout[3], layout[4]);
                var graph = DensityFunctions.shiftedNoise2d(sx, sz, layout[0], Holder.direct(params))
                    .mapAll(new DensityFunction.Visitor() {
                        public DensityFunction apply(DensityFunction node) { return node; }
                        public DensityFunction.NoiseHolder visitNoise(DensityFunction.NoiseHolder holder) {
                            return new DensityFunction.NoiseHolder(holder.noiseData(), noise);
                        }
                    });
                for (int[] p : samples) {
                    var point = new DensityFunction.SinglePointContext(p[0], p[1], p[2]);
                    double out = graph.compute(point);
                    double expected = noise.getValue(p[0] * layout[0] + sx.compute(point), 0.0, p[2] * layout[0] + sz.compute(point));
                    if (Double.doubleToRawLongBits(out) != Double.doubleToRawLongBits(expected)) {
                        throw new AssertionError("Native graph scaled the displacement unexpectedly");
                    }
                    System.out.printf("shift %d %d %d %d %d %s%n", seed, i, p[0], p[1], p[2],
                        hex.toHexDigits(Double.doubleToRawLongBits(out)));
                }
            }
        }
    }
}
