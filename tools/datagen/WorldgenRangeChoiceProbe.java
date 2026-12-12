import java.util.HexFormat;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.levelgen.DensityFunction;
import net.minecraft.world.level.levelgen.DensityFunctions;

// Calls only existing mapped 1.21.11 density functions; no server or EULA.
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenRangeChoiceProbe.java \
//   | grep -E '^range ' | diff -u tools/datagen/worldgen-range-choice-1.21.11.txt -
public class WorldgenRangeChoiceProbe {
    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var input = DensityFunctions.yClampedGradient(-64,320,1.5,-1.5);
        var yes = DensityFunctions.yClampedGradient(-64,320,-.75,.9).squeeze();
        var no = DensityFunctions.yClampedGradient(-64,320,1.25,-.375);
        var graph = DensityFunctions.rangeChoice(input,-.5,.75,yes,no);
        for (int y : new int[]{Integer.MIN_VALUE,-64,-63,0,31,32,33,50,64,100,191,192,193,194,319,320,321,Integer.MAX_VALUE}) {
            var p = new DensityFunction.SinglePointContext(17,y,-31);
            System.out.printf("range %d %s %s%n",y,
                HexFormat.of().toHexDigits(Double.doubleToRawLongBits(input.compute(p))),
                HexFormat.of().toHexDigits(Double.doubleToRawLongBits(graph.compute(p))));
        }
    }
}
