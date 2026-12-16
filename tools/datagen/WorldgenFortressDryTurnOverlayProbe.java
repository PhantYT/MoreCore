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

final class WorldgenFortressDryTurnOverlayProbe {
    private static final class UnknownTerrain extends RuntimeException {}
    private static final class ChestIntent extends RuntimeException {}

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

    public static void main(String[] args) throws Exception {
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
        long needsChest = 0;
        while (new LegacyRandomSource(needsChest).nextInt(3) != 0) needsChest++;
        long noChest = 0;
        while (new LegacyRandomSource(noChest).nextInt(3) == 0) noChest++;
        for (boolean left : new boolean[]{true, false})
        for (Direction facing : new Direction[]{Direction.NORTH, Direction.SOUTH, Direction.WEST, Direction.EAST})
        for (boolean reverse : new boolean[]{false, true})
        for (String mode : new String[]{"dry", "pending-out", "pending-in", "unknown"}) {
            boolean unknown = mode.equals("unknown");
            boolean pending = mode.startsWith("pending");
            int localX = left ? 3 : 1;
            int xOffset = switch (facing) {
                case NORTH, SOUTH -> localX;
                case EAST -> 3;
                case WEST -> 1;
                default -> throw new AssertionError(facing);
            };
            int zOffset = switch (facing) {
                case NORTH -> 1;
                case SOUTH -> 3;
                case EAST, WEST -> localX;
                default -> throw new AssertionError(facing);
            };
            int x = (mode.equals("pending-out") ? 16 : 15) - xOffset;
            var expectedChest = new BlockPos(x + xOffset,50,zOffset);
            var blocks = new HashMap<BlockPos, BlockState>();
            var clip = new BoundingBox(0, 0, 0, 15, 127, 15);
            long[] write = {0, 0xcbf29ce484222325L};
            int[] observed = {0, 0, 0};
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
                        if (at.equals(expectedChest)) {
                            if (!mode.equals("pending-in")) throw new AssertionError("unexpected chest observation");
                            throw new ChestIntent();
                        }
                        var placed = blocks.get(at);
                        if (placed != null) observed[Math.min(kind(placed),2)]++;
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
            var box = new BoundingBox(x,48,0,x+4,54,4);
            var constructor = new LegacyRandomSource(pending ? needsChest : noChest);
            StructurePiece turn = left
                ? new NetherFortressPieces.CastleSmallCorridorLeftTurnPiece(1, constructor, box, facing)
                : new NetherFortressPieces.CastleSmallCorridorRightTurnPiece(1, constructor, box, facing);
            var flag = turn.getClass().getDeclaredField("isNeedingChest");
            flag.setAccessible(true);
            if (flag.getBoolean(turn) != pending) throw new AssertionError("wrong constructor seed");
            var room = new NetherFortressPieces.RoomCrossing(
                1, new BoundingBox(9,39,0,15,47,6), facing.getOpposite());
            var skipped = new NetherFortressPieces.CastleCorridorTBalconyPiece(
                1, new BoundingBox(16,54,0,24,60,8), facing) {
                    @Override public void postProcess(WorldGenLevel world, net.minecraft.world.level.StructureManager manager,
                            net.minecraft.world.level.chunk.ChunkGenerator generator, net.minecraft.util.RandomSource random,
                            BoundingBox clip, ChunkPos chunk, BlockPos pivot) {
                        throw new AssertionError("horizontal miss dispatched");
                    }
                };
            List<StructurePiece> pieces = List.of(room, skipped, turn);
            var start = new StructureStart(fortress, chunk, 0,
                new PiecesContainer(List.copyOf(reverse ? pieces.reversed() : pieces)));
            var placementRandom = new LegacyRandomSource(42);
            String stopped = "none";
            try {
                start.placeInChunk(level,null,null,placementRandom,clip,chunk);
            } catch (UnknownTerrain expected) {
                stopped = "unknown";
            } catch (ChestIntent expected) {
                stopped = "pending-in";
            }
            if (!stopped.equals(unknown || mode.equals("pending-in") ? mode : "none"))
                throw new AssertionError("unexpected boundary: " + stopped);
            if (mode.equals("pending-out") && !flag.getBoolean(turn))
                throw new AssertionError("out-of-clip pending flag was consumed");
            if (placementRandom.nextInt() != new LegacyRandomSource(42).nextInt())
                throw new AssertionError("placement RNG changed");
            String hand = left ? "left" : "right";
            if (!stopped.equals("none"))
                System.out.printf("%s %s %d %s%n", hand, facing.getName(), reverse ? 1 : 0, mode);
            else System.out.printf("%s %s %d %s %d %016x %d %d%n",
                hand, facing.getName(), reverse ? 1 : 0, mode, write[0], write[1], marks[0],
                observed[0] + observed[1] + observed[2]);
        }
    }
}
