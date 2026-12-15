import java.lang.reflect.Proxy;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressPieces;

final class WorldgenFortressStartBlocksProbe {
    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        for (var facing : new Direction[]{Direction.NORTH, Direction.SOUTH, Direction.WEST, Direction.EAST}) {
            for (int mode = 0; mode < 4; mode++) {
                var rng = new LegacyRandomSource(42L);
                var piece = new NetherFortressPieces.StartPiece(rng, -21, 29);
                piece.setOrientation(facing);
                piece.move(0, -16, 0);
                var b = piece.getBoundingBox();
                var clip = switch (mode) {
                    case 0 -> b;
                    case 1 -> new BoundingBox(-16,b.minY(),32,-1,b.maxY(),47);
                    case 2 -> new BoundingBox(b.minX(),b.minY()+6,b.minZ(),b.maxX(),b.minY()+6,b.maxZ());
                    default -> new BoundingBox(100,b.minY(),100,115,b.maxY(),115);
                };
                long[] accum = {0, 0xcbf29ce484222325L};
                var level = (WorldGenLevel) Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                    new Class<?>[]{WorldGenLevel.class}, (p,m,a) -> {
                        if (m.getName().equals("getFluidState")) return net.minecraft.world.level.material.Fluids.EMPTY.defaultFluidState();
                        if (!m.getName().equals("setBlock")) throw new AssertionError(m);
                        var pos = (BlockPos)a[0];
                        var state = (BlockState)a[1];
                        if (!clip.isInside(pos) || !b.isInside(pos) || (int)a[2] != 2) throw new AssertionError(pos);
                        int kind = state.is(Blocks.NETHER_BRICKS) ? 1 : state.is(Blocks.AIR) ? 0 : -1;
                        if (kind < 0) throw new AssertionError(state);
                        accum[0]++;
                        for (int word : new int[]{pos.getX(),pos.getY(),pos.getZ(),kind})
                            accum[1] = (accum[1] ^ Integer.toUnsignedLong(word))*0x100000001b3L;
                        return true;
                    });
                piece.postProcess(level,null,null,rng,clip,new ChunkPos(-1,2),BlockPos.ZERO);
                System.out.printf("%s %d %d %d %d %d %016x%n",
                    facing.getName(),mode,b.minX(),b.minY(),b.minZ(),accum[0],accum[1]);
            }
        }
    }
}
