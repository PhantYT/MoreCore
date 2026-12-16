import java.lang.reflect.Proxy;
import java.util.HashMap;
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

final class WorldgenFortressCrossingOverlayProbe {
    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        for (Direction facing : new Direction[]{Direction.NORTH, Direction.SOUTH, Direction.WEST, Direction.EAST})
        for (boolean reverse : new boolean[]{false, true}) {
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
            for (int y : reverse ? new int[]{59,38} : new int[]{38,59}) {
                var piece = new NetherFortressPieces.BridgeCrossing(1, new BoundingBox(0,y,0,18,y+9,18), facing);
                piece.postProcess(level,null,null,new LegacyRandomSource(42),clip,new ChunkPos(0,0),BlockPos.ZERO);
            }
            if (observed[0] == 0) throw new AssertionError("fixture requires overlay observations");
            System.out.printf("%s %d %d %016x%n", facing.getName(),reverse?1:0,write[0],write[1]);
        }
    }
}
