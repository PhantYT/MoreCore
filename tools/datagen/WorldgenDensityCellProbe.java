import java.util.HexFormat;
import net.minecraft.util.Mth;

// Invokes only the mapped Java lerp helper; does not launch Minecraft.
// java -cp "$MAPPED_1_21_11_AND_LIBRARIES" tools/datagen/WorldgenDensityCellProbe.java \
//   | diff -u tools/datagen/worldgen-density-cell-1.21.11.txt -
public class WorldgenDensityCellProbe {
    public static void main(String[] args) {
        double[][] corners = {{1e-10,-9,4,.75,-.3,1e-6,-40,.125},{-0.,.7,-1.25,8.5,23,-7.2,-3,99}};
        int[][] sizes = {{4,8},{12,16}};
        int[][] points = {
            {-1,-1,-1},{-5,-9,-3},{-4,-8,-4},{0,0,0},{1,2,3},{7,15,0},{-9,127,-17},
            {Integer.MIN_VALUE,Integer.MIN_VALUE+1,Integer.MAX_VALUE},
            {Integer.MAX_VALUE,Integer.MAX_VALUE,Integer.MIN_VALUE},{-16,-9,-8}
        };
        for (int i=0;i<corners.length;i++) {
            for (int[] size : sizes) {
                System.out.printf("%d %d %d",i,size[0],size[1]);
                double[] c = corners[i];
                for (int[] p : points) {
                    double x = Math.floorMod(p[0],size[0])/(double)size[0];
                    double y = Math.floorMod(p[1],size[1])/(double)size[1];
                    double z = Math.floorMod(p[2],size[0])/(double)size[0];
                    double value = Mth.lerp3(y,x,z,c[0],c[1],c[2],c[3],c[4],c[5],c[6],c[7]);
                    System.out.print(" " + HexFormat.of().toHexDigits(Double.doubleToRawLongBits(value)));
                }
                System.out.println();
            }
        }
    }
}
