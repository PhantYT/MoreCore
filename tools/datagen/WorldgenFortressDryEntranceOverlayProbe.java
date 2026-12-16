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

final class WorldgenFortressDryEntranceOverlayProbe {
    private static final class UnknownTerrain extends RuntimeException {}
    private static final class LavaIntent extends RuntimeException {}

    private static void event(long[] state, BlockPos pos, int type) {
        state[0]++;
        for (int word : new int[]{pos.getX(), pos.getY(), pos.getZ(), type})
            state[1] = (state[1] ^ Integer.toUnsignedLong(word)) * 0x100000001b3L;
    }

    private static int kind(BlockState block) {
        if (block.is(Blocks.AIR)) return 0;
        if (block.is(Blocks.NETHER_BRICKS)) return 1;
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
        for (String mode : new String[]{"dry", "unknown", "lava"}) {
            boolean lava = mode.equals("lava");
            boolean unknown = mode.equals("unknown");
            int x = lava ? 9 : 10;
            var blocks = new HashMap<BlockPos, BlockState>();
            var clip = new BoundingBox(0, 0, 0, 15, 127, 15);
            long[] write = {0, 0xcbf29ce484222325L};
            int[] observed = {0, 0, 0, 0};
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
                            observed[seen >= 40 ? 3 : Math.min(seen, 2)]++;
                        }
                        if (unknown && placed == null) throw new UnknownTerrain();
                        yield placed != null ? placed : at.getY() <= 32
                            ? Blocks.NETHERRACK.defaultBlockState() : Blocks.AIR.defaultBlockState();
                    }
                    case "setBlock" -> {
                        var pos = (BlockPos)a[0];
                        var state = (BlockState)a[1];
                        if (!clip.isInside(pos) || !a[2].equals(2)) throw new AssertionError(pos);
                        if (state.is(Blocks.LAVA)) {
                            if (!lava || !pos.equals(new BlockPos(15, 53, 6))) throw new AssertionError(pos);
                            // The witness observes the attempt, not a lava write or scheduling.
                            throw new LavaIntent();
                        }
                        blocks.put(pos.immutable(), state);
                        event(write, pos, kind(state));
                        yield true;
                    }
                    default -> throw new AssertionError(m);
                });
            var lower = new NetherFortressPieces.RoomCrossing(
                1, new BoundingBox(9,40,0,15,48,6), facing.getOpposite());
            var entrance = new NetherFortressPieces.CastleEntrance(
                1, new LegacyRandomSource(3), new BoundingBox(x,48,0,x+12,61,12), facing);
            var skipped = new NetherFortressPieces.CastleEntrance(
                1, new LegacyRandomSource(3), new BoundingBox(16,54,0,28,67,12), facing) {
                    @Override public void postProcess(WorldGenLevel world, net.minecraft.world.level.StructureManager manager,
                            net.minecraft.world.level.chunk.ChunkGenerator generator, net.minecraft.util.RandomSource random,
                            BoundingBox clip, ChunkPos chunk, BlockPos pivot) {
                        throw new AssertionError("horizontal miss dispatched");
                    }
                };
            List<StructurePiece> pieces = List.of(lower, skipped, entrance);
            var start = new StructureStart(fortress, chunk, 0,
                new PiecesContainer(List.copyOf(reverse ? pieces.reversed() : pieces)));
            var placementRandom = new LegacyRandomSource(42);
            String observedBoundary = "dry";
            try {
                start.placeInChunk(level,null,null,placementRandom,clip,chunk);
            } catch (UnknownTerrain expected) {
                observedBoundary = "unknown";
            } catch (LavaIntent expected) {
                observedBoundary = "lava";
            }
            if (!observedBoundary.equals(mode)) throw new AssertionError(observedBoundary + " != " + mode);
            if (placementRandom.nextInt() != new LegacyRandomSource(42).nextInt())
                throw new AssertionError("placement RNG changed");
            if (mode.equals("dry")) {
                if (marks[0] == 0) throw new AssertionError("fixture requires fence marks");
                System.out.printf("%s %d dry %d %016x %d %d%n",
                    facing.getName(), reverse ? 1 : 0, write[0], write[1], marks[0],
                    observed[0] + observed[1] + observed[2] + observed[3]);
            } else System.out.printf("%s %d %s%n", facing.getName(), reverse ? 1 : 0, mode);
        }
    }
}
