// Direct owned Bastion evidence from loaded vanilla data. No server starts.
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.RegistryDataLoader;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.repository.ServerPacksSource;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.tags.TagLoader;
import net.minecraft.util.datafix.DataFixers;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.StructureManager;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.WorldgenRandom;
import net.minecraft.world.level.levelgen.WorldOptions;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.structure.placement.RandomSpreadStructurePlacement;
import net.minecraft.world.level.levelgen.structure.templatesystem.StructureTemplateManager;
import net.minecraft.world.level.storage.LevelStorageSource;

final class WorldgenNetherWeightedStartsProbe {
    private static void require(boolean valid) {
        if (!valid) throw new AssertionError("unexpected native bastion witness");
    }

    public static void main(String[] args) throws Exception {
        require(args.length == 0);
        var out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var directory = Files.createTempDirectory(Path.of("."), "owned-native-bastion-");
        try (var resources = new MultiPackResourceManager(PackType.SERVER_DATA,
                List.of(ServerPacksSource.createVanillaPackSource()));
             var access = LevelStorageSource.createDefault(directory.resolve("saves")).createAccess("fixture")) {
            var builtIn = RegistryAccess.fromRegistryOfRegistries(BuiltInRegistries.REGISTRY);
            var pending = TagLoader.loadTagsForExistingRegistries(resources, builtIn);
            var base = TagLoader.buildUpdatedLookups(builtIn, pending);
            var worldgen = RegistryDataLoader.load(resources, base, RegistryDataLoader.WORLDGEN_REGISTRIES);
            var templateCount = resources.listResources("structure/bastion", id -> id.getPath().endsWith(".nbt")).size();
            var manager = new StructureTemplateManager(resources, access, DataFixers.getDataFixer(),
                builtIn.lookupOrThrow(Registries.BLOCK));
            var netherKey = ResourceKey.create(Registries.STRUCTURE_SET, Identifier.withDefaultNamespace("nether_complexes"));
            var set = worldgen.lookupOrThrow(Registries.STRUCTURE_SET).getOrThrow(netherKey).value();
            var placement = (RandomSpreadStructurePlacement) set.placement();
            var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST, Identifier.withDefaultNamespace("nether"));
            var biomes = MultiNoiseBiomeSource.createFromPreset(
                worldgen.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
            var generator = new NoiseBasedChunkGenerator(biomes,
                worldgen.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
            var heights = LevelHeightAccessor.create(0, 256);
            var factory = PalettedContainerFactory.create(worldgen);
            var fortress = set.structures().getFirst().structure();
            var bastion = set.structures().getLast().structure();
            require(fortress.unwrapKey().orElseThrow().identifier().toString().equals("minecraft:fortress"));
            require(bastion.unwrapKey().orElseThrow().identifier().toString().equals("minecraft:bastion_remnant"));
            for (int[] query : new int[][]{{0,0,0}, {0,-1,-1}, {915884948,-1,-1}, {1,-27,27}}) {
                long seed = query[0];
                var random = RandomState.create(worldgen, NoiseGeneratorSettings.NETHER, seed);
                var state = generator.createState(worldgen.lookupOrThrow(Registries.STRUCTURE_SET), random, seed);
                var pos = placement.getPotentialStructureChunk(seed, query[1], query[2]);
                require(state.possibleStructureSets().stream().noneMatch(entry ->
                    entry.value() != set && entry.value().placement().isStructureChunk(state, pos.x, pos.z)));
                var chunk = new ProtoChunk(pos, UpgradeData.EMPTY, heights, factory, null);
                // Public manager, but no LevelAccessor: createStructures only delegates its
                // start map get/set to the supplied ProtoChunk. No locate/reference calls.
                var starts = new StructureManager(null, new WorldOptions(seed, true, false), null);
                var draw = new WorldgenRandom(new LegacyRandomSource(0));
                draw.setLargeFeatureSeed(seed, pos.x, pos.z);
                int initial = draw.nextInt(5);
                var first = initial < 2 ? fortress : bastion;
                var observed = new ArrayList<String>();
                var firstStart = first.value().generate(first, Level.NETHER, worldgen, generator,
                    biomes, random, manager, seed, pos, 0, heights, biome -> {
                        observed.add(biome.unwrapKey().orElseThrow().identifier().toString());
                        return first.value().biomes().contains(biome);
                    });
                require(observed.size() == 1);
                generator.createStructures(worldgen, state, starts, chunk, manager, Level.NETHER);
                var built = chunk.getAllStarts();
                require(built.size() == 1);
                var winner = built.values().iterator().next();
                require(winner.isValid());
                var winningType = built.containsKey(fortress.value()) ? "fortress" : "bastion_remnant";
                require(built.containsKey(fortress.value()) || built.containsKey(bastion.value()));
                if (firstStart.isValid()) {
                    require(built.containsKey(first.value()) && firstStart.getPieces().size() == winner.getPieces().size());
                } else {
                    require(first == bastion && built.containsKey(fortress.value()) && observed.getFirst().equals("minecraft:basalt_deltas"));
                }
                out.printf("%d %d %d %d %d %d %s %s %d%n", seed, query[1], query[2], pos.x, pos.z,
                    initial, observed.getFirst(), winningType, winner.getPieces().size());
            }
        } finally {
            try (var entries = Files.walk(directory)) {
                for (var path : entries.sorted(Comparator.reverseOrder()).toList()) Files.delete(path);
            }
        }
    }
}
