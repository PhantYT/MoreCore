// Closed native geometry probe. A zero draw selects the first entry in either pool.
import java.lang.reflect.Proxy;
import java.util.ArrayList;
import net.minecraft.SharedConstants;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.levelgen.structure.StructurePiece;
import net.minecraft.world.level.levelgen.structure.StructurePieceAccessor;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressPieces.*;

final class WorldgenFortressChildPortsProbe {
    public static void main(String[] args) {
        if (args.length != 0) throw new AssertionError();
        var out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var random = (RandomSource) Proxy.newProxyInstance(RandomSource.class.getClassLoader(),
            new Class<?>[]{RandomSource.class}, (proxy, method, argv) -> {
                if (method.getName().equals("nextInt")) return 0;
                throw new AssertionError(method);
            });
        for (var direction : new Direction[]{Direction.NORTH, Direction.SOUTH, Direction.WEST, Direction.EAST}) {
            for (int kind = 0; kind < 7; kind++) {
                var start = new StartPiece(random, -12, 14);
                var children = new ArrayList<StructurePiece>();
                var accessor = new StructurePieceAccessor() {
                    public void addPiece(StructurePiece p) { children.add(p); }
                    public StructurePiece findCollisionPiece(BoundingBox b) { return null; }
                };
                int x = -17, y = 67, z = 29;
                StructurePiece parent = switch (kind) {
                    case 0 -> BridgeStraight.createPiece(accessor, random, x, y, z, direction, 1);
                    case 1 -> BridgeCrossing.createPiece(accessor, x, y, z, direction, 1);
                    case 2 -> RoomCrossing.createPiece(accessor, x, y, z, direction, 1);
                    case 3 -> StairsRoom.createPiece(accessor, x, y, z, 1, direction);
                    case 4 -> MonsterThrone.createPiece(accessor, x, y, z, 1, direction);
                    case 5 -> CastleEntrance.createPiece(accessor, random, x, y, z, direction, 1);
                    default -> BridgeEndFiller.createPiece(accessor, random, x, y, z, direction, 1);
                };
                parent.addChildren(start, accessor, random);
                out.printf("%s %s", key(parent), direction.getName());
                printBox(out, parent.getBoundingBox());
                out.printf(" %d", children.size());
                for (var child : children) {
                    if (!key(child).equals(kind == 5 ? "minecraft:nesc" : "minecraft:nebs"))
                        throw new AssertionError(key(child));
                    out.printf(" %s %s", key(child), child.getOrientation().getName());
                    printBox(out, child.getBoundingBox());
                }
                out.println();
            }
        }
    }

    private static String key(StructurePiece piece) {
        return BuiltInRegistries.STRUCTURE_PIECE.getKey(piece.getType()).toString();
    }

    private static void printBox(java.io.PrintStream out, BoundingBox b) {
        out.printf(" %d %d %d %d %d %d", b.minX(), b.minY(), b.minZ(), b.maxX(), b.maxY(), b.maxZ());
    }
}
