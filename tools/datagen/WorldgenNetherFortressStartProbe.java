// Direct owned native fortress starts and tag observations, not the set's weighted winner.
import com.google.gson.JsonParser;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.util.Set;
import java.util.TreeSet;
import net.minecraft.SharedConstants;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.structure.placement.RandomSpreadStructurePlacement;

final class WorldgenNetherFortressStartProbe {
    private static Set<String> tag(String file) throws Exception {
        var path = "/data/minecraft/tags/worldgen/biome/" + file + ".json";
        try (var reader = new InputStreamReader(
                WorldgenNetherFortressStartProbe.class.getResourceAsStream(path), StandardCharsets.UTF_8)) {
            var values = JsonParser.parseReader(reader).getAsJsonObject().getAsJsonArray("values");
            var out = new TreeSet<String>();
            for (var item : values) out.add(item.getAsString());
            return out;
        }
    }

    private static void require(boolean valid) {
        if (!valid) throw new AssertionError("unexpected native fortress witness");
    }

    public static void main(String[] args) throws Exception {
        require(args.length == 0);
        var out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries = VanillaRegistries.createLookup();
        var structureSet = ResourceKey.create(Registries.STRUCTURE_SET, Identifier.withDefaultNamespace("nether_complexes"));
        var set = registries.lookupOrThrow(Registries.STRUCTURE_SET).getOrThrow(structureSet).value();
        var placement = (RandomSpreadStructurePlacement) set.placement();
        var fortress = set.structures().getFirst().structure();
        require(fortress.unwrapKey().orElseThrow().identifier().toString().equals("minecraft:fortress"));
        require(tag("has_structure/nether_fortress").equals(Set.of("#minecraft:is_nether")));
        var allowed = tag("is_nether");
        var bastion = tag("has_structure/bastion_remnant");
        require(allowed.size() == 5 && bastion.size() == 4 && allowed.containsAll(bastion));
        out.println("fortress=" + String.join(",", allowed));
        out.println("bastion_remnant=" + String.join(",", bastion));

        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST, Identifier.withDefaultNamespace("nether"));
        var biomes = MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator = new NoiseBasedChunkGenerator(biomes,
            registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        var heights = LevelHeightAccessor.create(0, 256);
        for (long seed : new long[]{0, 1, 915884948}) {
            var rand = RandomState.create(registries, NoiseGeneratorSettings.NETHER, seed);
            for (var query : new int[][]{{0,0},{-1,-1},{27,-27}}) {
                var chunk = placement.getPotentialStructureChunk(seed, query[0], query[1]);
                var recorded = new java.util.ArrayList<String>();
                var start = fortress.value().generate(fortress, Level.NETHER, RegistryAccess.EMPTY,
                    generator, biomes, rand, null, seed, chunk, 0, heights, biome -> {
                        var name = biome.unwrapKey().orElseThrow().identifier().toString();
                        recorded.add(name);
                        return allowed.contains(name);
                    });
                require(start.isValid() && recorded.size() == 1);
                require(!fortress.value().generate(fortress, Level.NETHER, RegistryAccess.EMPTY, generator,
                    biomes, rand, null, seed, chunk, 0, heights, biome -> false).isValid());
                for (var offset : new int[][]{{1,0},{-1,0},{0,1},{0,-1}}) {
                    var neighbor = new ChunkPos(chunk.x + offset[0], chunk.z + offset[1]);
                    require(!neighbor.equals(placement.getPotentialStructureChunk(seed, neighbor.x, neighbor.z)));
                }
                var box = start.getBoundingBox();
                out.printf("%d %d %d %d %d %s %d %d %d %d %d %d %d%n",
                    seed, query[0], query[1], chunk.x, chunk.z, recorded.getFirst(),
                    start.getPieces().size(), box.minX(), box.minY(), box.minZ(), box.maxX(), box.maxY(), box.maxZ());
            }
        }
    }
}
