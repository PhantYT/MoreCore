import java.util.HexFormat;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.levelgen.DensityFunction;
import net.minecraft.world.level.levelgen.DensityFunctions;

// Calls only existing mapped 1.21.11 density functions; no server or EULA.
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenVerticalSlideProbe.java \
//   | grep -E '^slide ' | diff -u tools/datagen/worldgen-vertical-slide-1.21.11.txt -
public class WorldgenVerticalSlideProbe {
    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        int[][] bounds={{-64,-40,240,256},{-64,-40,304,320},{0,24,112,128}};
        double[][] values={{.1171875,-.078125,-.3125,.9375},{.4,-.078125,1.3,-.25},{-.55,.725,-.95,1.7}};
        int[][] points={
            {Integer.MIN_VALUE,-65,-64,-63,-41,-40,-39,0,239,240,242,255,256,257,Integer.MAX_VALUE},
            {Integer.MIN_VALUE,-65,-64,-63,-41,-40,-39,0,303,304,306,319,320,321,Integer.MAX_VALUE},
            {Integer.MIN_VALUE,-1,0,1,23,24,25,111,112,114,127,128,129,130,Integer.MAX_VALUE}
        };
        for(int i=0;i<bounds.length;i++) {
            var b=bounds[i]; var v=values[i];
            var source=DensityFunctions.yClampedGradient(-100,420,v[2],v[3]);
            var low=DensityFunctions.yClampedGradient(b[0],b[1],0,1);
            var high=DensityFunctions.yClampedGradient(b[2],b[3],1,0);
            var graph=DensityFunctions.lerp(low,v[0],DensityFunctions.lerp(high,v[1],source));
            for(int y:points[i]) {
                var ctx=new DensityFunction.SinglePointContext(17,y,-31);
                System.out.printf("slide %d %d %s %s%n",i,y,
                    HexFormat.of().toHexDigits(Double.doubleToRawLongBits(source.compute(ctx))),
                    HexFormat.of().toHexDigits(Double.doubleToRawLongBits(graph.compute(ctx))));
            }
        }
    }
}
