// Direct owned Bastion evidence from loaded vanilla data. No server starts.
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.QuartPos;
import net.minecraft.world.level.block.Rotation;
import net.minecraft.world.level.levelgen.structure.Structure;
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

final class WorldgenNetherNativeBiomeGateProbe {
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
            String[] templates = {"units/air_base", "hoglin_stable/air_base",
                "treasure/big_air_full", "bridge/starting_pieces/entrance_base"};
            for (int i = 0; i < templates.length; i++) {
                var size = manager.get(Identifier.withDefaultNamespace("bastion/" + templates[i])).orElseThrow().getSize();
                out.printf("size %d %d %d %d%n", i, size.getX(), size.getY(), size.getZ());
            }
            int rotationMask = 0;
            int templateMask = 0;
            int fallback = 0;
            for (int[] query : new int[][]{{0,0,0}, {0,-1,-1}, {915884948,-1,-1}, {1,-27,27},
                    {0,27,-27}, {0,-27,27}, {0,-28,-28}, {0,56,-85}, {0,112,56}, {0,-170,180},
                    {1,0,0}, {1,-1,-1}, {1,27,-27}, {1,-28,-28}, {1,56,-85}, {1,112,56}, {1,-170,180}}) {
                long seed = query[0];
                var random = RandomState.create(worldgen, NoiseGeneratorSettings.NETHER, seed);
                var state = generator.createState(worldgen.lookupOrThrow(Registries.STRUCTURE_SET), random, seed);
                var pos = placement.getPotentialStructureChunk(seed, query[1], query[2]);
                for (int[] delta : new int[][]{{1,0},{-1,0},{0,1},{0,-1}}) {
                    var neighbor = new net.minecraft.world.level.ChunkPos(pos.x + delta[0], pos.z + delta[1]);
                    require(!neighbor.equals(placement.getPotentialStructureChunk(seed, neighbor.x, neighbor.z)));
                }
                var chunk = new ProtoChunk(pos, UpgradeData.EMPTY, heights, factory, null);
                var starts = new StructureManager(null, new WorldOptions(seed, true, false), null);
                var draw = new WorldgenRandom(new LegacyRandomSource(0));
                draw.setLargeFeatureSeed(seed, pos.x, pos.z);
                int initial = draw.nextInt(5);
                draw.setLargeFeatureSeed(seed, pos.x, pos.z);
                int rotation = Rotation.getRandom(draw).ordinal();
                int template = draw.nextInt(4);
                rotationMask |= 1 << rotation;
                templateMask |= 1 << template;

                var context = new Structure.GenerationContext(worldgen, generator, biomes, random,
                    manager, seed, pos, heights, ignored -> true);
                var bastionPos = bastion.value().findValidGenerationPoint(context).orElseThrow().position();
                var fortressPos = fortress.value().findValidGenerationPoint(context).orElseThrow().position();
                require(fortressPos.getX() == pos.getMinBlockX() && fortressPos.getY() == 64
                    && fortressPos.getZ() == pos.getMinBlockZ());
                var fortressBiome = biomes.getNoiseBiome(QuartPos.fromBlock(fortressPos.getX()), QuartPos.fromBlock(fortressPos.getY()),
                    QuartPos.fromBlock(fortressPos.getZ()), random.sampler());
                var bastionBiome = biomes.getNoiseBiome(QuartPos.fromBlock(bastionPos.getX()), QuartPos.fromBlock(bastionPos.getY()),
                    QuartPos.fromBlock(bastionPos.getZ()), random.sampler());
                var observed = new ArrayList<String>();
                var first = initial < 2 ? fortress : bastion;
                var firstStart = first.value().generate(first, Level.NETHER, worldgen, generator, biomes, random,
                    manager, seed, pos, 0, heights, biome -> {
                        observed.add(biome.unwrapKey().orElseThrow().identifier().toString());
                        return first.value().biomes().contains(biome);
                    });
                String fortressName = fortressBiome.unwrapKey().orElseThrow().identifier().toString();
                String bastionName = bastionBiome.unwrapKey().orElseThrow().identifier().toString();
                require(observed.equals(List.of(initial < 2 ? fortressName : bastionName)));
                require(fortress.value().biomes().contains(fortressBiome));
                generator.createStructures(worldgen, state, starts, chunk, manager, Level.NETHER);
                var built = chunk.getAllStarts();
                boolean fortressWon = built.containsKey(fortress.value());
                require(fortressWon != built.containsKey(bastion.value()));
                var winner = built.get(fortressWon ? fortress.value() : bastion.value());
                require(winner.isValid());
                var winningType = fortressWon ? "fortress" : "bastion_remnant";
                if (firstStart.isValid()) {
                    require(built.containsKey(first.value()));
                } else {
                    require(initial >= 2 && !bastion.value().biomes().contains(bastionBiome)
                        && built.containsKey(fortress.value()) && bastionName.equals("minecraft:basalt_deltas"));
                    fallback++;
                }
                out.printf("%d %d %d %d %d %d %d %d %d %d %d %s %s %s %d%n", seed, query[1], query[2],
                    pos.x, pos.z, initial, rotation, template, bastionPos.getX(), bastionPos.getY(),
                    bastionPos.getZ(), fortressName, bastionName, winningType, winner.getPieces().size());
            }
            require(rotationMask == 15 && templateMask == 15 && fallback != 0);
        } finally {
            try (var entries = Files.walk(directory)) {
                for (var path : entries.sorted(Comparator.reverseOrder()).toList()) Files.delete(path);
            }
        }
    }
}
