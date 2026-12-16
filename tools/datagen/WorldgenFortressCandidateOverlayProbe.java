import java.lang.reflect.Proxy;
import java.util.HashMap;
import java.util.List;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.RegistryDataLoader;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.repository.ServerPacksSource;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.tags.TagLoader;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.block.FenceBlock;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.resources.ResourceKey;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.structure.Structure;
import net.minecraft.world.level.levelgen.structure.StructurePiece;
import net.minecraft.world.level.levelgen.structure.StructureStart;
import net.minecraft.world.level.levelgen.structure.pieces.PiecesContainer;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressStructure;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.material.Fluids;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressPieces;

final class WorldgenFortressCandidateOverlayProbe {
    private static final class UnknownTerrain extends RuntimeException {}

    private static void event(long[] state, BlockPos pos, int type) {
        state[0]++;
        for (int word : new int[]{pos.getX(), pos.getY(), pos.getZ(), type})
            state[1] = (state[1] ^ Integer.toUnsignedLong(word)) * 0x100000001b3L;
    }

    private static int kind(BlockState block) {
        if (block.is(Blocks.AIR)) return 0;
        if (block.is(Blocks.NETHER_BRICKS)) return 1;
        if (!block.is(Blocks.NETHER_BRICK_FENCE) || block.getValue(FenceBlock.WATERLOGGED))
            throw new AssertionError(block);
        return 16 + (block.getValue(FenceBlock.NORTH) ? 1 : 0)
            + (block.getValue(FenceBlock.EAST) ? 2 : 0)
            + (block.getValue(FenceBlock.SOUTH) ? 4 : 0)
            + (block.getValue(FenceBlock.WEST) ? 8 : 0);
    }

    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        try (var resources = new MultiPackResourceManager(PackType.SERVER_DATA,
                List.of(ServerPacksSource.createVanillaPackSource()))) {
            var builtIn = RegistryAccess.fromRegistryOfRegistries(BuiltInRegistries.REGISTRY);
            var pending = TagLoader.loadTagsForExistingRegistries(resources, builtIn);
            var registries = RegistryDataLoader.load(resources, TagLoader.buildUpdatedLookups(builtIn, pending),
                RegistryDataLoader.WORLDGEN_REGISTRIES);
            run(args, registries);
        }
    }

    private static void run(String[] args, RegistryAccess.Frozen registries) {
        var factory = PalettedContainerFactory.create(registries);
        var height = LevelHeightAccessor.create(0, 128);
        var setKey = ResourceKey.create(Registries.STRUCTURE_SET, Identifier.withDefaultNamespace("nether_complexes"));
        var fortress = registries.lookupOrThrow(Registries.STRUCTURE_SET).getOrThrow(setKey).value()
            .structures().getFirst().structure();
        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST, Identifier.withDefaultNamespace("nether"));
        var source = MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator = new NoiseBasedChunkGenerator(source,
            registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        boolean fallback = args.length == 1 && args[0].equals("--basalt-fallback");
        if (args.length != (fallback ? 1 : 0)) throw new IllegalArgumentException("expected --basalt-fallback");
        // The native Nether biome-gate witness separately exercises the actual
        // weighted Bastion failure and confirms the 107-piece winning start.
        long seed = fallback ? 915884948L : 0;
        var candidate = fallback ? new ChunkPos(-25, -26) : new ChunkPos(15, 2);
        var randomState = RandomState.create(registries, NoiseGeneratorSettings.NETHER, seed);
        var start = fortress.value().generate(fortress, Level.NETHER, registries,
            generator, source, randomState, null, seed, candidate, 0,
            LevelHeightAccessor.create(0, 256), biome -> {
                var name = biome.unwrapKey().orElseThrow().identifier().getPath();
                if (fallback && !name.equals("basalt_deltas")) throw new AssertionError(name);
                return fortress.value().biomes().contains(biome);
            });
        if (!start.isValid() || start.getPieces().size() != (fallback ? 107 : 129))
            throw new AssertionError("missing native start");
        var bounds = start.getBoundingBox();
        int witnessed = 0;
        boolean refused = false;
        int seenKinds = 0;
        for (int cx = Math.floorDiv(bounds.minX(), 16); cx <= Math.floorDiv(bounds.maxX(), 16); ++cx)
        for (int cz = Math.floorDiv(bounds.minZ(), 16); cz <= Math.floorDiv(bounds.maxZ(), 16); ++cz) {
            var chunk = new ChunkPos(cx, cz);
            var clip = new BoundingBox(chunk.getMinBlockX(), 0, chunk.getMinBlockZ(),
                chunk.getMaxBlockX(), 127, chunk.getMaxBlockZ());
            var selected = start.getPieces().stream().filter(p -> p.getBoundingBox().intersects(clip)).toList();
            int mask = 0;
            for (var p : selected) mask |= pieceMask(p);
            if ((mask & 64) != 0) {
                if (!refused) {
                    refused = true;
                    System.out.printf("%d %d %d %d %d %d %d refused%n", seed, candidate.x, candidate.z,
                        cx, cz, start.getPieces().size(), selected.size());
                }
                continue;
            }
            // Keep each newly supported stair clip as a separate exact witness.
            if (selected.isEmpty() || selected.size() > 8
                    || ((mask & 128) == 0 && (mask & ~seenKinds) == 0 && witnessed >= 3))
                continue;
            seenKinds |= mask;
            witnessed++;
            var blocks = new HashMap<BlockPos, BlockState>();
            long[] write = {0, 0xcbf29ce484222325L};
            int[] observed = {0, 0, 0};
            int[] marks = {0};
            var protoChunk = new ProtoChunk(chunk, UpgradeData.EMPTY, height, factory, null) {
                @Override public void markPosForPostprocessing(BlockPos p) {
                    var written = blocks.get(p);
                    if (written == null || !written.is(Blocks.NETHER_BRICK_FENCE)) throw new AssertionError(p);
                    event(write, p, 32);
                    marks[0]++;
                }
            };
            var level = (WorldGenLevel) Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                new Class<?>[]{WorldGenLevel.class}, (p,m,a) -> switch (m.getName()) {
                    case "getMinY" -> 0;
                    case "getFluidState" -> Fluids.EMPTY.defaultFluidState();
                    case "getChunk" -> protoChunk;
                    case "getBlockState" -> {
                        var at = (BlockPos)a[0];
                        var placed = blocks.get(at);
                        if (placed != null) observed[Math.min(kind(placed),2)]++;
                        yield placed != null ? placed : at.getY() <= 32
                            ? Blocks.NETHERRACK.defaultBlockState() : Blocks.AIR.defaultBlockState();
                    }
                    case "setBlock" -> {
                        var pos = (BlockPos)a[0];
                        var state = (BlockState)a[1];
                        if (!clip.isInside(pos) || !a[2].equals(2)) throw new AssertionError(pos);
                        blocks.put(pos.immutable(), state);
                        event(write, pos, kind(state));
                        yield true;
                    }
                    default -> throw new AssertionError(m);
                });
            var placementRandom = new LegacyRandomSource(42);
            start.placeInChunk(level,null,generator,placementRandom,clip,chunk);
            if (placementRandom.nextInt() != new LegacyRandomSource(42).nextInt())
                throw new AssertionError("placement RNG changed");
            System.out.printf("%d %d %d %d %d %d %d %d %d %016x %d%n",
                seed, candidate.x, candidate.z, cx, cz, start.getPieces().size(), selected.size(),
                mask, write[0], write[1], marks[0]);
        }
        if (!refused || witnessed < 3) throw new AssertionError("insufficient witness clips");
    }

    private static int pieceMask(StructurePiece p) {
        if (p instanceof NetherFortressPieces.BridgeCrossing) return 1;
        if (p instanceof NetherFortressPieces.BridgeStraight) return 2;
        if (p instanceof NetherFortressPieces.RoomCrossing) return 4;
        if (p instanceof NetherFortressPieces.BridgeEndFiller) return 8;
        if (p instanceof NetherFortressPieces.CastleSmallCorridorPiece) return 16;
        if (p instanceof NetherFortressPieces.CastleSmallCorridorCrossingPiece) return 32;
        if (p instanceof NetherFortressPieces.StairsRoom) return 128;
        return 64;
    }
}
