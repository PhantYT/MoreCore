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
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.WorldgenRandom;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressPieces;
import net.minecraft.world.level.levelgen.structure.pieces.StructurePiecesBuilder;
import net.minecraft.world.level.levelgen.structure.placement.RandomSpreadStructurePlacement;

final class WorldgenFortressInitialPortsProbe {
    private static Set<String> tag(String file) throws Exception {
        var path = "/data/minecraft/tags/worldgen/biome/" + file + ".json";
        try (var reader = new InputStreamReader(
                WorldgenFortressInitialPortsProbe.class.getResourceAsStream(path), StandardCharsets.UTF_8)) {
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

        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST, Identifier.withDefaultNamespace("nether"));
        var biomes = MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator = new NoiseBasedChunkGenerator(biomes,
            registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        var heights = LevelHeightAccessor.create(0, 256);
        for (long seed : new long[]{0, 1, -1, Long.MIN_VALUE, Long.MAX_VALUE, 915884948}) {
            var rand = RandomState.create(registries, NoiseGeneratorSettings.NETHER, seed);
            for (var query : new int[][]{{0,0},{-1,-1},{27,-27},{-27,27},{-28,-28}}) {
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
                var random = new WorldgenRandom(new LegacyRandomSource(0));
                random.setLargeFeatureSeed(seed, chunk.x, chunk.z);
                var first = new NetherFortressPieces.StartPiece(random, chunk.getBlockX(2), chunk.getBlockZ(2));
                var before = first.getBoundingBox();
                var placed = start.getPieces().getFirst();
                var after = placed.getBoundingBox();
                require(first.getOrientation() == placed.getOrientation());
                require(before.minX() == after.minX() && before.maxX() == after.maxX());
                require(before.minZ() == after.minZ() && before.maxZ() == after.maxZ());
                var builder = new StructurePiecesBuilder();
                builder.addPiece(first);
                first.addChildren(first, builder, random);
                var children = builder.build().pieces();
                require(children.size() == 4 && first.pendingChildren.equals(children.subList(1, 4)));
                int x = before.minX(), z = before.minZ(), y = before.minY() + 3;
                int[] north = {x + 8, y, z - 1}, south = {x + 8, y, z + 19};
                int[] west = {x - 1, y, z + 8}, east = {x + 19, y, z + 8};
                int[][] ports = switch (first.getOrientation()) {
                    case NORTH -> new int[][]{north, west, east};
                    case SOUTH -> new int[][]{south, west, east};
                    case WEST -> new int[][]{west, north, south};
                    case EAST -> new int[][]{east, north, south};
                    default -> throw new AssertionError("not a horizontal start");
                };
                int moveY = after.minY() - before.minY();
                out.printf("%d %d %d %d %d", seed, query[0], query[1], chunk.x, chunk.z);
                for (int i = 0; i < ports.length; i++) {
                    var child = children.get(i + 1);
                    var full = start.getPieces().get(i + 1);
                    var early = child.getBoundingBox();
                    var moved = full.getBoundingBox();
                    var port = ports[i];
                    require(child.getType() == full.getType() && child.getOrientation() == full.getOrientation());
                    require(child.getGenDepth() == 1 && full.getGenDepth() == 1);
                    require(early.minX() == moved.minX() && early.maxX() == moved.maxX()
                        && early.minZ() == moved.minZ() && early.maxZ() == moved.maxZ()
                        && early.minY() + moveY == moved.minY() && early.maxY() + moveY == moved.maxY());
                    require(early.isInside(port[0], port[1], port[2]));
                    out.printf(" %d %d %d", port[0], port[1], port[2]);
                }
                out.println();
            }
        }
    }
}
