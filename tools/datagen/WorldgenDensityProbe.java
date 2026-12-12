import java.util.HexFormat;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.levelgen.DensityFunction;
import net.minecraft.world.level.levelgen.DensityFunctions;

// Calls only existing mapped 1.21.11 density functions; no server or EULA.
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenDensityProbe.java \
//   | grep -E '^(grad|squeeze) ' | diff -u tools/datagen/worldgen-density-1.21.11.txt -
public class WorldgenDensityProbe {
    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        int[][] heights = {{-64,320},{12,15},{-2032,2031},{-80,100}};
        double[][] edges = {{1.5,-1.5},{0.9,-0.35},{-0.24,2.4},{0.2,0.8}};
        int[] points = {Integer.MIN_VALUE,-2033,-2032,-2031,-65,-64,-63,0,1,11,12,13,14,15,16,319,320,2030,2031,2032,Integer.MAX_VALUE};
        for (int i=0;i<heights.length;i++) {
            var n = DensityFunctions.yClampedGradient(heights[i][0],heights[i][1],edges[i][0],edges[i][1]);
            for (int y : points) {
                double d = n.compute(new DensityFunction.SinglePointContext(17,y,-31));
                System.out.printf("grad %d %d %s%n",i,y,HexFormat.of().toHexDigits(Double.doubleToRawLongBits(d)));
            }
        }
        for (double v : new double[]{-64,-2,-1,-0.99999,-.75,-.1,-0.0,0.0,0x1.0p-20,0.1,0.75,0.99999,1.,2.,64}) {
            double d = DensityFunctions.constant(v).squeeze().compute(new DensityFunction.SinglePointContext(0,0,0));
            System.out.printf("squeeze %s %s%n",HexFormat.of().toHexDigits(Double.doubleToRawLongBits(v)),
                HexFormat.of().toHexDigits(Double.doubleToRawLongBits(d)));
        }
    }
}
