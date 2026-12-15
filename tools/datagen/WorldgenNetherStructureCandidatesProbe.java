// Observe configured placement candidates only, not biomes or structure starts.
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.levelgen.structure.placement.RandomSpreadStructurePlacement;

final class WorldgenNetherStructureCandidatesProbe {
    public static void main(String[] args) {
        if (args.length != 0) throw new IllegalArgumentException("no arguments");
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var key = ResourceKey.create(Registries.STRUCTURE_SET, Identifier.withDefaultNamespace("nether_complexes"));
        var set = VanillaRegistries.createLookup().lookupOrThrow(Registries.STRUCTURE_SET).getOrThrow(key).value();
        var placement = (RandomSpreadStructurePlacement) set.placement();
        System.out.printf("spacing=%d separation=%d spread=%s%n", placement.spacing(), placement.separation(), placement.spreadType());
        for (var entry : set.structures()) {
            System.out.printf("%s %d%n", entry.structure().unwrapKey().orElseThrow().identifier(), entry.weight());
        }
        int[][] queries = {{0,0},{26,26},{-1,-1},{-27,-27},{-28,-28},{27,-27},{-27,27},
                           {1874997,-1874997},{-1874997,1874997}};
        for (long seed : new long[]{0, 1, -1, Long.MIN_VALUE, Long.MAX_VALUE, 915884948}) {
            for (var query : queries) {
                var out = placement.getPotentialStructureChunk(seed, query[0], query[1]);
                if (!out.equals(placement.getPotentialStructureChunk(seed, out.x, out.z)))
                    throw new AssertionError("candidate is not its own region's result");
                for (var off : new int[][]{{1,0},{-1,0},{0,1},{0,-1}}) {
                    int x = out.x + off[0], z = out.z + off[1];
                    var other = placement.getPotentialStructureChunk(seed, x, z);
                    if (other.x == x && other.z == z)
                        throw new AssertionError("adjacent result unexpectedly qualifies");
                }
                System.out.printf("%d %d %d %d %d%n", seed, query[0], query[1], out.x, out.z);
            }
        }
    }
}
