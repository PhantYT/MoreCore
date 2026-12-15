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
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.structure.placement.RandomSpreadStructurePlacement;
import net.minecraft.world.level.levelgen.structure.templatesystem.StructureTemplateManager;
import net.minecraft.world.level.storage.LevelStorageSource;

final class WorldgenNetherBastionStartProbe {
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
            var bastion = set.structures().stream().map(entry -> entry.structure())
                .filter(holder -> holder.unwrapKey().orElseThrow().identifier().toString().equals("minecraft:bastion_remnant"))
                .findFirst().orElseThrow();
            var placement = (RandomSpreadStructurePlacement) set.placement();
            var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST, Identifier.withDefaultNamespace("nether"));
            var biomes = MultiNoiseBiomeSource.createFromPreset(
                worldgen.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
            var generator = new NoiseBasedChunkGenerator(biomes,
                worldgen.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
            var heights = LevelHeightAccessor.create(0, 256);
            out.printf("templates=%d%n", templateCount);
            int nonempty = 0;
            int rejected = 0;
            for (long seed : new long[]{0, 1, 915884948}) {
                var random = RandomState.create(worldgen, NoiseGeneratorSettings.NETHER, seed);
                for (var query : new int[][]{{0,0},{-1,-1},{27,-27},{-27,27},{-28,-28}}) {
                    var chunk = placement.getPotentialStructureChunk(seed, query[0], query[1]);
                    var observed = new ArrayList<String>();
                    var start = bastion.value().generate(bastion, Level.NETHER, worldgen, generator,
                        biomes, random, manager, seed, chunk, 0, heights, biome -> {
                            observed.add(biome.unwrapKey().orElseThrow().identifier().toString());
                            return bastion.value().biomes().contains(biome);
                        });
                    require(observed.size() == 1);
                    require(!bastion.value().generate(bastion, Level.NETHER, worldgen, generator,
                        biomes, random, manager, seed, chunk, 0, heights, ignored -> false).isValid());
                    if (start.isValid()) {
                        nonempty++;
                        var box = start.getBoundingBox();
                        out.printf("%d %d %d %d %d %s %d %d %d %d %d %d %d%n",
                            seed, query[0], query[1], chunk.x, chunk.z, observed.getFirst(),
                            start.getPieces().size(), box.minX(), box.minY(), box.minZ(), box.maxX(), box.maxY(), box.maxZ());
                    } else {
                        rejected++;
                        out.printf("%d %d %d %d %d %s invalid%n",
                            seed, query[0], query[1], chunk.x, chunk.z, observed.getFirst());
                    }
                }
            }
            require(nonempty != 0 && rejected != 0);
            out.printf("valid=%d invalid=%d%n", nonempty, rejected);
        } finally {
            try (var entries = Files.walk(directory)) {
                for (var path : entries.sorted(Comparator.reverseOrder()).toList()) Files.delete(path);
            }
        }
    }
}
