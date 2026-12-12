import com.mojang.datafixers.util.Pair;
import java.util.HexFormat;
import java.util.List;
import java.util.Scanner;
import net.minecraft.world.level.biome.Climate;

// Replays input columns against mapped Java 1.21.11, with no server startup.
// Compare stdout byte-for-byte to the input fixture.
public class WorldgenClimateProbe {
    static Climate.Parameter band(float[] range) {
        return Climate.Parameter.span(range[0],range[1]);
    }

    static Climate.ParameterPoint point(float[][] r,float bias) {
        return Climate.parameters(band(r[0]),band(r[1]),band(r[2]),band(r[3]),band(r[4]),band(r[5]),bias);
    }

    public static void main(String[] args) {
        float[] n = {-1,1};
        var profiles = new Climate.ParameterList<Integer>(List.of(
            Pair.of(point(new float[][]{{-.8f,-.2f},{.1f,.3f},n,n,{-.5f,.5f},n},.15f),0),
            Pair.of(point(new float[][]{{.15f,.6f},n,{.3f,.6f},n,n,{-.2f,.2f}},.1f),1),
            Pair.of(point(new float[][]{{-.1f,.15f},{-.5f,.5f},{-.25f,.25f},{-.4f,.4f},{-.3f,.3f},{-.2f,.2f}},0),2)
        ));
        var single = Climate.Parameter.span(-.35f,.2f);
        var hex = HexFormat.of();
        try (var input = new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cells = input.nextLine().split(" ");
                switch (cells[0]) {
                    case "quant" -> {
                        float f = Float.intBitsToFloat(Integer.parseUnsignedInt(cells[1],16));
                        long q = Climate.quantizeCoord(f);
                        int bits = Float.floatToRawIntBits(Climate.unquantizeCoord(q));
                        System.out.printf("quant %s %d %s%n",cells[1],q,hex.toHexDigits(bits));
                    }
                    case "band" -> {
                        long v = Long.parseLong(cells[1]);
                        System.out.printf("band %d %d%n",v,single.distance(v));
                    }
                    case "rank" -> {
                        var f = new float[6];
                        for (int j=0;j<6;j++) f[j]=Float.parseFloat(cells[j+1]);
                        var target = Climate.target(f[0],f[1],f[2],f[3],f[4],f[5]);
                        int result = profiles.findValueBruteForce(target);
                        if (profiles.findValue(target) != result) throw new AssertionError("Native ranking differs");
                        System.out.printf("rank %s %d%n",String.join(" ",java.util.Arrays.copyOfRange(cells,1,7)),result);
                    }
                    default -> throw new IllegalArgumentException(cells[0]);
                }
            }
        }
    }
}
