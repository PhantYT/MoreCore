import java.lang.reflect.Proxy;
import java.util.HashMap;
import java.util.List;
import com.mojang.serialization.Lifecycle;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.block.FenceBlock;
import net.minecraft.world.level.block.StairBlock;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.core.HolderSet;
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

final class WorldgenFortressStalkOverlayProbe {
    private static final class UnknownTerrain extends RuntimeException {}

    private static void event(long[] state, BlockPos pos, int type) {
        state[0]++;
        for (int word : new int[]{pos.getX(), pos.getY(), pos.getZ(), type})
            state[1] = (state[1] ^ Integer.toUnsignedLong(word)) * 0x100000001b3L;
    }

    private static int kind(BlockState block) {
        if (block.is(Blocks.AIR)) return 0;
        if (block.is(Blocks.NETHER_BRICKS)) return 1;
        if (block == Blocks.SOUL_SAND.defaultBlockState()) return 44;
        if (block == Blocks.NETHER_WART.defaultBlockState()) return 45;
        if (block.is(Blocks.NETHER_BRICK_STAIRS)) {
            var facing = block.getValue(StairBlock.FACING);
            if (block != Blocks.NETHER_BRICK_STAIRS.defaultBlockState().setValue(StairBlock.FACING, facing))
                throw new AssertionError(block);
            return 40 + switch (facing) {
                case NORTH -> 0;
                case EAST -> 1;
                case SOUTH -> 2;
                case WEST -> 3;
                default -> throw new AssertionError(facing);
            };
        }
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
        var registries = VanillaRegistries.createLookup();
        var biomes = new MappedRegistry<Biome>(Registries.BIOME, Lifecycle.stable());
        registries.lookupOrThrow(Registries.BIOME).listElements()
            .forEach(b -> biomes.register(b.key(), b.value(), RegistrationInfo.BUILT_IN));
        var access = new RegistryAccess.ImmutableRegistryAccess(List.of(biomes.freeze()));
        var factory = PalettedContainerFactory.create(access);
        var height = LevelHeightAccessor.create(0, 128);
        var fortress = new NetherFortressStructure(new Structure.StructureSettings(HolderSet.empty()));
        for (Direction facing : new Direction[]{Direction.NORTH, Direction.SOUTH, Direction.WEST, Direction.EAST})
        for (boolean reverse : new boolean[]{false, true})
        for (boolean unknown : new boolean[]{false, true}) {
            var blocks = new HashMap<BlockPos, BlockState>();
            var clip = new BoundingBox(0, 0, 0, 15, 127, 15);
            long[] write = {0, 0xcbf29ce484222325L};
            int[] observed = {0, 0, 0, 0, 0, 0};
            int[] marks = {0};
            var chunk = new ChunkPos(0, 0);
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
                        if (placed != null) {
                            int seen = kind(placed);
                            observed[seen >= 44 ? seen - 40 : seen >= 40 ? 3 : Math.min(seen, 2)]++;
                        }
                        if (unknown && placed == null) throw new UnknownTerrain();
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
            boolean alongX = facing.getAxis() == Direction.Axis.X;
            var lower = new NetherFortressPieces.CastleStalkRoom(
                1, new BoundingBox(0,38,0,12,51,12), facing);
            var overWart = new NetherFortressPieces.CastleSmallCorridorCrossingPiece(
                1, alongX ? new BoundingBox(4,44,2,8,50,6) : new BoundingBox(2,44,4,6,50,8),
                facing.getOpposite());
            var overSoil = new NetherFortressPieces.CastleSmallCorridorCrossingPiece(
                1, alongX ? new BoundingBox(4,43,8,8,49,12) : new BoundingBox(8,43,4,12,49,8),
                facing);
            var skipped = new NetherFortressPieces.CastleStalkRoom(
                1, new BoundingBox(16,54,0,28,67,12), facing) {
                    @Override public void postProcess(WorldGenLevel world, net.minecraft.world.level.StructureManager manager,
                            net.minecraft.world.level.chunk.ChunkGenerator generator, net.minecraft.util.RandomSource random,
                            BoundingBox clip, ChunkPos chunk, BlockPos pivot) {
                        throw new AssertionError("horizontal miss dispatched");
                    }
                };
            List<StructurePiece> pieces = List.of(lower, overWart, skipped, overSoil);
            var start = new StructureStart(fortress, chunk, 0,
                new PiecesContainer(List.copyOf(reverse ? pieces.reversed() : pieces)));
            var placementRandom = new LegacyRandomSource(42);
            boolean refused = false;
            try {
                start.placeInChunk(level,null,null,placementRandom,clip,chunk);
            } catch (UnknownTerrain expected) {
                refused = true;
            }
            if (refused != unknown) throw new AssertionError("unknown terrain policy");
            if (placementRandom.nextInt() != new LegacyRandomSource(42).nextInt())
                throw new AssertionError("placement RNG changed");
            if (!unknown && marks[0] == 0) throw new AssertionError("fixture requires fence marks");
            if (refused) System.out.printf("%s %d unknown%n", facing.getName(), reverse ? 1 : 0);
            else {
                if (!reverse && (observed[4] == 0 || observed[5] == 0))
                    throw new AssertionError("fixture requires soil and wart support observations");
                System.out.printf("%s %d %d %016x %d %d %d%n",
                    facing.getName(), reverse ? 1 : 0, write[0], write[1], marks[0], observed[4], observed[5]);
            }
        }
    }
}
