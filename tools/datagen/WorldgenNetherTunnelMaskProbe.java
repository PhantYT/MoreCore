// Offline Java 1.21.11: carve bounded, disposable ProtoChunks using the actual Nether carver.
// No server, generated region, or saved world is accessed.
import com.google.gson.JsonParser;
import com.mojang.serialization.Lifecycle;
import java.io.InputStreamReader;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;
import java.util.BitSet;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.Set;
import java.util.List;
import java.util.Locale;
import java.util.function.Function;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Holder;
import net.minecraft.core.HolderSet;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.data.worldgen.Carvers;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.util.valueproviders.FloatProvider;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.biome.Biomes;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.chunk.CarvingMask;
import net.minecraft.world.level.chunk.ChunkAccess;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.world.level.levelgen.Aquifer;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.WorldgenRandom;
import net.minecraft.world.level.levelgen.carver.CarvingContext;
import net.minecraft.world.level.levelgen.carver.CaveCarverConfiguration;
import net.minecraft.world.level.levelgen.carver.NetherWorldCarver;
import org.apache.commons.lang3.mutable.MutableBoolean;

class WorldgenNetherTunnelMaskProbe {
    private static final class Probe extends NetherWorldCarver {
        private CarveSkipChecker capturedFloor;
        private boolean captureOnly;
        private long visited;
        private long digest;
        private long materialDigest;
        private int lava, air, unchanged;

        Probe() {
            super(CaveCarverConfiguration.CODEC);
        }

        @Override
        protected void createRoom(CarvingContext context, CaveCarverConfiguration config,
                ChunkAccess chunk, Function<BlockPos, Holder<Biome>> biomes, Aquifer aquifer,
                double x, double y, double z, float width, double yScale, CarvingMask mask, CarveSkipChecker skip) {
            if (!captureOnly) throw new AssertionError("unexpected room");
            capturedFloor = skip;
        }

        @Override
        protected void createTunnel(CarvingContext context, CaveCarverConfiguration config,
                ChunkAccess chunk, Function<BlockPos, Holder<Biome>> biomes, long seed, Aquifer aquifer,
                double x, double y, double z, double xRadius, double yRadius, float thickness, float yaw, float pitch,
                int firstStep, int steps, double yScale, CarvingMask mask, CarveSkipChecker skip) {
            if (captureOnly) {
                capturedFloor = skip;
            } else {
                super.createTunnel(context, config, chunk, biomes, seed, aquifer, x, y, z, xRadius, yRadius,
                    thickness, yaw, pitch, firstStep, steps, yScale, mask, skip);
            }
        }

        @Override
        protected boolean carveBlock(CarvingContext context, CaveCarverConfiguration config,
                ChunkAccess chunk, Function<BlockPos, Holder<Biome>> biomes, CarvingMask mask,
                BlockPos.MutableBlockPos block, BlockPos.MutableBlockPos temporary, Aquifer aquifer,
                MutableBoolean hitSurface) {
            int x = block.getX() & 15, y = block.getY(), z = block.getZ() & 15;
            if (!mask.get(x, y, z)) throw new AssertionError("mask must be set before replacement");
            int ordinal = x | (z << 4) | (y << 8);
            visited++;
            digest = (digest ^ ordinal) * 0x100000001b3L;
            boolean changed = super.carveBlock(context, config, chunk, biomes, mask, block, temporary, aquifer, hitSurface);
            int result;
            if (changed) {
                if (chunk.getBlockState(block).is(Blocks.LAVA)) { lava++; result = 1; }
                else if (chunk.getBlockState(block).is(Blocks.CAVE_AIR)) { air++; result = 2; }
                else throw new AssertionError("unexpected replacement material");
            } else {
                unchanged++;
                result = 0;
            }
            materialDigest = (materialDigest ^ ((ordinal << 2) | result)) * 0x100000001b3L;
            return changed;
        }

        private void reset() {
            visited = lava = air = unchanged = 0;
            digest = materialDigest = 0xcbf29ce484222325L;
        }

        void sphere(PrintStream out, String label, CarvingContext context, CaveCarverConfiguration config,
                ProtoChunk target, Holder<Biome> holder, double x, double y, double z, double hr, double vr) {
            reset();
            boolean changed = carveEllipsoid(context, config, target, at -> holder, null, x, y, z, hr, vr,
                target.getOrCreateCarvingMask(), capturedFloor);
            report(out, label, changed);
        }

        void path(PrintStream out, CarvingContext context, CaveCarverConfiguration config, ProtoChunk target,
                Holder<Biome> holder) {
            reset();
            createTunnel(context, config, target, at -> holder, 0x7fff000000000032L, null, 29_999_975, 40, -29_999_965,
                1, 1, Float.intBitsToFloat(0x40933333), Float.intBitsToFloat(0x3f19999a), Float.intBitsToFloat(0x3dcccccd),
                0, 90, 5, target.getOrCreateCarvingMask(), capturedFloor);
            report(out, "path", lava + air > 0);
        }

        private void report(PrintStream out, String label, boolean changed) {
            out.printf(Locale.ROOT, "sweep %s %d %016x %016x %d %d %d %s%n",
                label, visited, digest, materialDigest, lava, air, unchanged, changed);
        }
    }

    private static Block material(int x, int y, int z) {
        return switch ((x * 17 + y * 13 + z * 7) % 19) {
            case 0 -> Blocks.BEDROCK;
            case 1 -> Blocks.GLASS;
            case 2 -> Blocks.AIR;
            case 3 -> Blocks.LAVA;
            case 4 -> Blocks.BASALT;
            case 5 -> Blocks.WARPED_NYLIUM;
            case 6 -> Blocks.SOUL_SAND;
            default -> Blocks.NETHERRACK;
        };
    }

    private static ProtoChunk sample(ChunkPos pos, LevelHeightAccessor height, PalettedContainerFactory factory) {
        var chunk = new ProtoChunk(pos, UpgradeData.EMPTY, height, factory, null);
        if (chunk.isUpgrading()) throw new AssertionError("not a new scratch chunk");
        for (int y = 0; y < 128; y++) {
            for (int z = 0; z < 16; z++) {
                for (int x = 0; x < 16; x++) {
                    chunk.setBlockState(new BlockPos(pos.getBlockX(x), y, pos.getBlockZ(z)),
                        material(x, y, z).defaultBlockState());
                }
            }
        }
        // Must be skipped even if an ellipsoid reaches this currently replaceable block.
        chunk.getOrCreateCarvingMask().set(8, 31, 8);
        return chunk;
    }

    private static void reportMask(PrintStream out, ProtoChunk chunk) {
        var bitset = BitSet.valueOf(chunk.getOrCreateCarvingMask().toArray());
        var runs = new StringBuilder();
        for (int i = bitset.nextSetBit(0); i >= 0;) {
            int end = bitset.nextClearBit(i);
            if (!runs.isEmpty()) runs.append(',');
            runs.append(i).append(':').append(end - i);
            i = bitset.nextSetBit(end);
        }
        out.printf(Locale.ROOT, "mask %d %s%n", bitset.cardinality(), runs);
        long hash = 0xcbf29ce484222325L;
        var kinds = List.of(Blocks.BEDROCK, Blocks.GLASS, Blocks.AIR, Blocks.LAVA, Blocks.BASALT,
            Blocks.WARPED_NYLIUM, Blocks.SOUL_SAND, Blocks.NETHERRACK, Blocks.CAVE_AIR);
        var pos = chunk.getPos();
        for (int y = 0; y < 128; y++) for (int z = 0; z < 16; z++) for (int x = 0; x < 16; x++) {
            int kind = kinds.indexOf(chunk.getBlockState(new BlockPos(pos.getBlockX(x), y, pos.getBlockZ(z))).getBlock());
            if (kind < 0) throw new AssertionError("unexpected final material");
            hash = (hash ^ kind) * 0x100000001b3L;
        }
        out.printf(Locale.ROOT, "terrain %016x%n", hash);
    }

    // Registry bootstrap does not perform the server's tag-reload phase. For this offline
    // fixture, resolve the exact native default tag from the mapped JAR, including nested tags.
    private static void readBlockTag(Identifier tag, Set<Identifier> active, Set<Identifier> blocks) throws Exception {
        if (!active.add(tag)) throw new AssertionError("recursive block tag " + tag);
        String path = "/data/" + tag.getNamespace() + "/tags/block/" + tag.getPath() + ".json";
        try (var stream = WorldgenNetherTunnelMaskProbe.class.getResourceAsStream(path)) {
            if (stream == null) throw new AssertionError("missing native block tag " + path);
            var json = JsonParser.parseReader(new InputStreamReader(stream, StandardCharsets.UTF_8)).getAsJsonObject();
            for (var value : json.getAsJsonArray("values")) {
                String entry = value.getAsString();
                if (entry.startsWith("#")) readBlockTag(Identifier.parse(entry.substring(1)), active, blocks);
                else blocks.add(Identifier.parse(entry));
            }
        }
        active.remove(tag);
    }

    private static CaveCarverConfiguration withNativeTag(CaveCarverConfiguration config) throws Exception {
        Set<Identifier> tags = new LinkedHashSet<>();
        readBlockTag(Identifier.parse("minecraft:nether_carver_replaceables"), new HashSet<>(), tags);
        List<Holder<Block>> blocks = tags.stream()
            .<Holder<Block>>map(id -> BuiltInRegistries.BLOCK.get(id).orElseThrow()).toList();
        if (blocks.size() < 10) throw new AssertionError("incomplete native tag");
        var floor = CaveCarverConfiguration.class.getDeclaredField("floorLevel");
        floor.setAccessible(true);
        return new CaveCarverConfiguration(config.probability, config.y, config.yScale, config.lavaLevel,
            config.debugSettings, HolderSet.direct(blocks), config.horizontalRadiusMultiplier,
            config.verticalRadiusMultiplier, (FloatProvider) floor.get(config));
    }

    public static void main(String[] args) throws Exception {
        var out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries = VanillaRegistries.createLookup();
        var noise = registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER);
        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,
            Identifier.withDefaultNamespace("nether"));
        var source = MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator = new NoiseBasedChunkGenerator(source, noise);
        var height = LevelHeightAccessor.create(0, 256);
        var biomes = new MappedRegistry<Biome>(Registries.BIOME, Lifecycle.stable());
        registries.lookupOrThrow(Registries.BIOME).listElements()
            .forEach(b -> biomes.register(b.key(), b.value(), RegistrationInfo.BUILT_IN));
        var access = new RegistryAccess.ImmutableRegistryAccess(List.of(biomes.freeze()));
        var factory = PalettedContainerFactory.create(access);
        var holder = biomes.getOrThrow(Biomes.NETHER_WASTES);
        var configured = registries.lookupOrThrow(Registries.CONFIGURED_CARVER).getOrThrow(Carvers.NETHER_CAVE).value();
        var config = withNativeTag((CaveCarverConfiguration) configured.config());
        out.println("tag " + config.replaceable.stream().map(b -> BuiltInRegistries.BLOCK.getKey(b.value()).getPath())
            .sorted().collect(java.util.stream.Collectors.joining(",")));
        var probe = new Probe();
        var state = RandomState.create(registries, NoiseGeneratorSettings.NETHER, 0);
        var context = new CarvingContext(generator, access, height, null, state, noise.value().surfaceRule());
        if (context.getMinGenY() != 0 || context.getGenDepth() != 128) throw new AssertionError("native generation range");

        // Obtain the actual skip callback from native CaveWorldCarver.carve (constant Nether floor).
        // This dry step captures the callback without tracing or writing blocks.
        var empty = new ProtoChunk(new ChunkPos(0, 0), UpgradeData.EMPTY, height, factory, null);
        probe.captureOnly = true;
        for (int i = 0; probe.capturedFloor == null && i < 128; i++) {
            var random = new WorldgenRandom(new LegacyRandomSource(i));
            probe.carve(context, config, empty, at -> holder, random, null, empty.getPos(), empty.getOrCreateCarvingMask());
        }
        probe.captureOnly = false;
        if (probe.capturedFloor == null || empty.getOrCreateCarvingMask().toArray().length != 0) {
            throw new AssertionError("native floor capture failed");
        }

        var controlled = sample(new ChunkPos(-1, 2), height, factory);
        int bx = controlled.getPos().getMinBlockX(), bz = controlled.getPos().getMinBlockZ();
        probe.sphere(out, "floor", context, config, controlled, holder, bx + 2.5, 2.0, bz + 1.5, 5, 12);
        probe.sphere(out, "waterline", context, config, controlled, holder, bx + 8.5, 33.0, bz + 8.5, 4, 6);
        probe.sphere(out, "overlap", context, config, controlled, holder, bx + 10.0, 32.5, bz + 9.0, 4, 6);
        probe.sphere(out, "duplicate", context, config, controlled, holder, bx + 10.0, 32.5, bz + 9.0, 4, 6);
        probe.sphere(out, "roof", context, config, controlled, holder, bx + 14.5, 121.0, bz + 14.5, 5, 12);
        probe.sphere(out, "cull", context, config, controlled, holder, bx + 200.0, 60.0, bz + 8.5, 3, 10);
        reportMask(out, controlled);

        var onPath = sample(new ChunkPos(1_874_998, -1_874_998), height, factory);
        probe.path(out, context, config, onPath, holder);
        reportMask(out, onPath);
    }
}
