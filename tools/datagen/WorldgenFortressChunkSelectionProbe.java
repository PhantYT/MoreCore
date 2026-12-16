import java.util.ArrayList;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.HolderSet;
import net.minecraft.server.Bootstrap;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.StructureManager;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.chunk.ChunkGenerator;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.levelgen.structure.Structure;
import net.minecraft.world.level.levelgen.structure.StructureStart;
import net.minecraft.world.level.levelgen.structure.pieces.PiecesContainer;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressPieces;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressStructure;

/** Calls native StructureStart; tracking pieces do not touch the world. */
final class WorldgenFortressChunkSelectionProbe {
    static final class Marker extends NetherFortressPieces.BridgeCrossing {
        private final int id;
        private final List<Integer> dispatched;

        Marker(int id, int x, int y, int z, Direction facing, List<Integer> dispatched) {
            super(1, new BoundingBox(x, y, z, x + 18, y + 9, z + 18), facing);
            this.id = id;
            this.dispatched = dispatched;
        }

        @Override public void postProcess(WorldGenLevel world, StructureManager manager,
                ChunkGenerator generator, RandomSource random, BoundingBox clip,
                ChunkPos chunk, BlockPos pivot) {
            dispatched.add(id);
        }
    }

    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var fortress = new NetherFortressStructure(new Structure.StructureSettings(HolderSet.empty()));
        for (boolean reverse : new boolean[]{false, true}) {
            var dispatched = new ArrayList<Integer>();
            var markers = new ArrayList<>(List.of(
                new Marker(0, 16, 40, 0, Direction.NORTH, dispatched),
                new Marker(1, 15, 50, 0, Direction.SOUTH, dispatched),
                new Marker(2, 0, 30, 0, Direction.WEST, dispatched),
                new Marker(3, -18, 60, -18, Direction.EAST, dispatched),
                new Marker(4, 0, 61, 0, Direction.NORTH, dispatched),
                new Marker(5, 0, 39, 16, Direction.WEST, dispatched),
                new Marker(6, 0, 60, 0, Direction.EAST, dispatched)));
            var start = new StructureStart(fortress, new ChunkPos(0, 0), 0,
                new PiecesContainer(List.copyOf(reverse ? markers.reversed() : markers)));
            for (int[] y : new int[][]{{40,60},{39,61},{0,127},{200,210}}) {
                dispatched.clear();
                start.placeInChunk(null, null, null, new LegacyRandomSource(42),
                    new BoundingBox(0, y[0], 0, 15, y[1], 15), new ChunkPos(0, 0));
                System.out.printf("%d %d %d", reverse ? 1 : 0, y[0], y[1]);
                for (int id : dispatched) System.out.printf(" %d", id);
                System.out.println();
            }
        }
    }
}
