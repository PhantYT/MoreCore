import java.util.Collections;
import java.util.HashMap;
import java.util.HexFormat;
import java.util.IdentityHashMap;
import java.util.Scanner;
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.levelgen.DensityFunction;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.synth.BlendedNoise;

// Mapped 1.21.11 registry-only. Feed the .txt fixture on stdin and compare ^nether-base lines.
public class WorldgenNetherBaseNoiseProbe {
    public static void main(String[] args) {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries=VanillaRegistries.createLookup();
        var density=registries.lookupOrThrow(Registries.DENSITY_FUNCTION);
        var key=ResourceKey.create(Registries.DENSITY_FUNCTION,Identifier.withDefaultNamespace("nether/base_3d_noise"));
        var base=(BlendedNoise)density.getOrThrow(key).value();
        var seeded=new HashMap<Long,BlendedNoise>();
        var hex=HexFormat.of();
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                long seed=Long.parseLong(cell[1]);
                int x=Integer.parseInt(cell[2]), y=Integer.parseInt(cell[3]), z=Integer.parseInt(cell[4]);
                var found=seeded.computeIfAbsent(seed,v->{
                    var state=RandomState.create(registries,NoiseGeneratorSettings.NETHER,v);
                    var identities=Collections.<BlendedNoise>newSetFromMap(new IdentityHashMap<>());
                    state.router().finalDensity().mapAll(new DensityFunction.Visitor() {
                        public DensityFunction apply(DensityFunction d) {
                            if (d instanceof BlendedNoise b) identities.add(b);
                            return d;
                        }
                    });
                    if (identities.size()!=1) throw new AssertionError("Unexpected raw base count");
                    return identities.iterator().next();
                });
                var point=new DensityFunction.SinglePointContext(x,y,z);
                long bits=Double.doubleToRawLongBits(found.compute(point));
                long direct=Double.doubleToRawLongBits(base.withNewRandom(new LegacyRandomSource(seed)).compute(point));
                long next=Double.doubleToRawLongBits(base.withNewRandom(new LegacyRandomSource(seed+1)).compute(point));
                if (bits!=direct || bits==next) throw new AssertionError("Unexpected raw Nether seed stream");
                out.printf("nether-base %d %d %d %d %s%n",seed,x,y,z,hex.toHexDigits(bits));
            }
        }
    }
}
