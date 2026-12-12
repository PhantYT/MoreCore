import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.List;
import java.util.Scanner;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.biome.Climate;
import net.minecraft.world.level.levelgen.DensityFunction;

// Registry bootstrap only. Redirect the quart fixture to stdin, filter ^quart, and compare stdout.
public class WorldgenClimateQuartProbe {
    static DensityFunction axis(int i, int[] origin, List<Integer> calls) {
        return (DensityFunction) Proxy.newProxyInstance(DensityFunction.class.getClassLoader(),
            new Class<?>[]{DensityFunction.class}, (proxy,m,args) -> {
                if (!m.getName().equals("compute")) throw new AssertionError(m.getName());
                var at = (DensityFunction.FunctionContext)args[0];
                int x=at.blockX(), y=at.blockY(), z=at.blockZ();
                if (x != origin[0] || y != origin[1] || z != origin[2]) throw new AssertionError("Wrong block origin");
                calls.add(i);
                return switch(i) {
                    case 0 -> x%97/113.0+.0000999999997;
                    case 1 -> z%89/97.0-.0001;
                    case 2 -> y%101/123.0+.0001;
                    case 3 -> x%31/90.0-z%17/73.0;
                    case 4 -> y%17/45.0-x%23/91.0;
                    case 5 -> z%29/71.0+y%19/85.0;
                    default -> throw new AssertionError(i);
                };
            });
    }
    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                int x=Integer.parseInt(cell[1]), y=Integer.parseInt(cell[2]), z=Integer.parseInt(cell[3]);
                int[] pos={Math.multiplyExact(x,4),Math.multiplyExact(y,4),Math.multiplyExact(z,4)};
                var calls=new ArrayList<Integer>();
                var s=new Climate.Sampler(axis(0,pos,calls),axis(1,pos,calls),axis(2,pos,calls),
                    axis(3,pos,calls),axis(4,pos,calls),axis(5,pos,calls),List.of());
                var c=s.sample(x,y,z);
                if (!calls.equals(List.of(0,1,2,3,4,5))) throw new AssertionError("Wrong axis order");
                System.out.printf("quart %d %d %d %d %d %d %d %d %d%n",x,y,z,
                    c.temperature(),c.humidity(),c.continentalness(),c.erosion(),c.depth(),c.weirdness());
            }
        }
    }
}
