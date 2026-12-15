// Direct owned Bastion evidence from loaded vanilla data. No server starts.
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.lang.reflect.Proxy;
import java.util.HashSet;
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
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.WorldGenLevel;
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

final class WorldgenNetherStructureReferencesProbe {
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
            long seed = 0;
            var random = RandomState.create(worldgen, NoiseGeneratorSettings.NETHER, seed);
            var origin = placement.getPotentialStructureChunk(seed, -28, -28);
            var owned = new ProtoChunk(origin, UpgradeData.EMPTY, heights, factory, null);
            var start = fortress.value().generate(fortress, Level.NETHER, worldgen, generator,
                biomes, random, manager, seed, origin, 0, heights, fortress.value().biomes()::contains);
            require(start.isValid());
            owned.setStartForStructure(fortress.value(), start);
            var box = start.getBoundingBox();
            out.printf("source %d %d %d %d %d %d %d%n", origin.x, origin.z, box.minX(), box.minZ(),
                box.maxX(), box.maxZ(), origin.toLong());
            var structures = new StructureManager(null, new WorldOptions(seed, true, false), null);
            for (var pair : new int[][]{{-32,-45},{-39,-51},{-40,-51},{-24,-45},{-23,-45}}) {
                var pos = new ChunkPos(pair[0], pair[1]);
                var target = pos.equals(origin) ? owned : new ProtoChunk(pos, UpgradeData.EMPTY, heights, factory, null);
                var reads = new ArrayList<ChunkPos>();
                var level = (WorldGenLevel) Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                    new Class<?>[]{WorldGenLevel.class}, (proxy, method, argv) -> {
                        if (!method.getName().equals("getChunk") || argv == null || argv.length != 2)
                            throw new AssertionError("unexpected WorldGenLevel operation: " + method.getName());
                        var read = new ChunkPos((int) argv[0], (int) argv[1]);
                        reads.add(read);
                        if (read.equals(origin)) return owned;
                        if (read.equals(pos)) return target;
                        return new ProtoChunk(read, UpgradeData.EMPTY, heights, factory, null);
                    });
                generator.createReferences(level, structures, target);
                require(reads.size() == 289 && new HashSet<>(reads).size() == 289);
                require(reads.getFirst().equals(new ChunkPos(pos.x - 8, pos.z - 8)));
                require(reads.getLast().equals(new ChunkPos(pos.x + 8, pos.z + 8)));
                var keys = target.getReferencesForStructure(fortress.value());
                require(keys.size() <= 1);
                out.printf("%d %d %d %s %s%n", pos.x, pos.z, reads.size(),
                    reads.contains(origin) ? "read" : "not-read",
                    keys.isEmpty() ? "none" : Long.toString(keys.iterator().nextLong()));
            }
        } finally {
            try (var entries = Files.walk(directory)) {
                for (var path : entries.sorted(Comparator.reverseOrder()).toList()) Files.delete(path);
            }
        }
    }
}
