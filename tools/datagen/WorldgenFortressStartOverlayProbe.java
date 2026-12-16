import java.lang.reflect.Proxy;
import java.util.HashMap;
import java.util.List;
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

final class WorldgenFortressStartOverlayProbe {
    private static final class UnknownTerrain extends RuntimeException {}

    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var fortress = new NetherFortressStructure(new Structure.StructureSettings(HolderSet.empty()));
        for (Direction facing : new Direction[]{Direction.NORTH, Direction.SOUTH, Direction.WEST, Direction.EAST})
        for (boolean reverse : new boolean[]{false, true})
        for (boolean unknown : new boolean[]{false, true}) {
            var blocks = new HashMap<BlockPos, BlockState>();
            var clip = new BoundingBox(0, 0, 0, 15, 127, 15);
            long[] write = {0, 0xcbf29ce484222325L};
            long[] observed = {0};
            var level = (WorldGenLevel) Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                new Class<?>[]{WorldGenLevel.class}, (p,m,a) -> switch (m.getName()) {
                    case "getMinY" -> 0;
                    case "getFluidState" -> Fluids.EMPTY.defaultFluidState();
                    case "getBlockState" -> {
                        var at = (BlockPos)a[0];
                        var placed = blocks.get(at);
                        if (placed != null) observed[0]++;
                        if (unknown && placed == null) throw new UnknownTerrain();
                        yield placed != null ? placed : at.getY() <= 32
                            ? Blocks.NETHERRACK.defaultBlockState() : Blocks.AIR.defaultBlockState();
                    }
                    case "setBlock" -> {
                        var pos = (BlockPos)a[0];
                        var state = (BlockState)a[1];
                        int kind = state.is(Blocks.AIR) ? 0 : state.is(Blocks.NETHER_BRICKS) ? 1 : -1;
                        if (!clip.isInside(pos) || kind < 0 || !a[2].equals(2)) throw new AssertionError(pos);
                        blocks.put(pos.immutable(), state);
                        write[0]++;
                        for (int word : new int[]{pos.getX(),pos.getY(),pos.getZ(),kind})
                            write[1]=(write[1]^Integer.toUnsignedLong(word))*0x100000001b3L;
                        yield true;
                    }
                    default -> throw new AssertionError(m);
                });
            var lower = new NetherFortressPieces.BridgeCrossing(
                1, new BoundingBox(0,38,0,18,47,18), facing);
            var upper = new NetherFortressPieces.BridgeCrossing(
                1, new BoundingBox(0,59,0,18,68,18), facing.getOpposite());
            var filler = new NetherFortressPieces.BridgeEndFiller(1, new LegacyRandomSource(3),
                new BoundingBox(7,46,0,11,55,7), Direction.SOUTH);
            var skippedHorizontal = new NetherFortressPieces.BridgeEndFiller(1, new LegacyRandomSource(3),
                new BoundingBox(16,46,0,20,55,7), Direction.SOUTH) {
                    @Override public void postProcess(WorldGenLevel world, net.minecraft.world.level.StructureManager manager,
                            net.minecraft.world.level.chunk.ChunkGenerator generator, net.minecraft.util.RandomSource random,
                            BoundingBox clip, ChunkPos chunk, BlockPos pivot) {
                        throw new AssertionError("horizontal miss dispatched");
                    }
                };
            var skippedVertical = new NetherFortressPieces.BridgeCrossing(
                1, new BoundingBox(0,128,0,18,137,18), Direction.SOUTH) {
                    @Override public void postProcess(WorldGenLevel world, net.minecraft.world.level.StructureManager manager,
                            net.minecraft.world.level.chunk.ChunkGenerator generator, net.minecraft.util.RandomSource random,
                            BoundingBox clip, ChunkPos chunk, BlockPos pivot) {
                        throw new AssertionError("vertical miss dispatched");
                    }
                };
            List<StructurePiece> pieces = List.of(skippedVertical, lower, skippedHorizontal, filler, upper);
            var chunk = new ChunkPos(0,0);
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
            if (!unknown && observed[0] == 0) throw new AssertionError("fixture requires overlay observations");
            int fillerSeed = new LegacyRandomSource(3).nextInt();
            if (refused) System.out.printf("%s %d %d unknown%n", facing.getName(), reverse ? 1 : 0, fillerSeed);
            else System.out.printf("%s %d %d %d %016x%n",
                facing.getName(), reverse ? 1 : 0, fillerSeed, write[0], write[1]);
        }
    }
}
