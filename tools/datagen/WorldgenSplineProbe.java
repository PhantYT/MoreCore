import java.util.HexFormat;
import net.minecraft.util.BoundedFloatFunction;
import net.minecraft.util.CubicSpline;

// Directly calls the mapped Java spline; does not launch Minecraft.
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenSplineProbe.java \
//   | diff -u tools/datagen/worldgen-spline-1.21.11.txt -
public class WorldgenSplineProbe {
    public static void main(String[] args) {
        float[][][] layouts = {
            {{0,0,1},{1,1,1}},
            {{-2,.75F,-.5F},{-.5F,-1,1.3F},{.4F,1.2F,-.7F},{2,-.25F,3}},
            {{.25F,.33333334F,-.75F}},
            {{-1,-0.0F,-0.0F},{0,0,0},{1,-0.0F,0}}
        };
        var coordinate = new BoundedFloatFunction<Float>() {
            public float apply(Float x) { return x; }
            public float minValue() { return -1024; }
            public float maxValue() { return 1024; }
        };
        for (int i=0;i<layouts.length;i++) {
            var builder = CubicSpline.builder(coordinate);
            for (float[] k : layouts[i]) builder.addPoint(k[0], k[1], k[2]);
            var spline = builder.build();
            System.out.print(i);
            for (float x : new float[]{
                -6,-2,Float.intBitsToFloat(0xbf000001),-.5F,Float.intBitsToFloat(0xbeffffff),
                -.3F,-0.0F,0,.125F,.25F,.4F,.55F,1,1.25F,2,9
            }) System.out.print(" " + HexFormat.of().toHexDigits(Float.floatToRawIntBits(spline.apply(x))));
            System.out.println();
        }
    }
}
