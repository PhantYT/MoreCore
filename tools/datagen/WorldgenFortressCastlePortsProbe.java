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

final class WorldgenFortressCastlePortsProbe {
    public static void main(String[] args) {
        if (args.length != 0) throw new AssertionError();
        var out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        for (var direction : new Direction[]{Direction.NORTH, Direction.SOUTH, Direction.WEST, Direction.EAST}) {
            for (int kind = 0; kind < 7; kind++) {
              for (int mode = 0; mode < (kind == 5 ? 4 : 1); mode++) {
                final int bits = mode;
                var random = (RandomSource) Proxy.newProxyInstance(RandomSource.class.getClassLoader(),
                    new Class<?>[]{RandomSource.class}, new java.lang.reflect.InvocationHandler() {
                        int port;
                        public Object invoke(Object proxy, java.lang.reflect.Method method, Object[] argv) {
                            if (!method.getName().equals("nextInt")) throw new AssertionError(method);
                            if (argv != null && (int) argv[0] == 8) return (bits >> port++ & 1) == 1 ? 7 : 0;
                            return 0;
                        }
                    });
                var start = new StartPiece(random, -12, 14);
                var children = new ArrayList<StructurePiece>();
                var accessor = new StructurePieceAccessor() {
                    public void addPiece(StructurePiece p) { children.add(p); }
                    public StructurePiece findCollisionPiece(BoundingBox b) { return null; }
                };
                int x = -17, y = 67, z = 29;
                StructurePiece parent = switch (kind) {
                    case 0 -> CastleSmallCorridorPiece.createPiece(accessor, x, y, z, direction, 1);
                    case 1 -> CastleSmallCorridorCrossingPiece.createPiece(accessor, x, y, z, direction, 1);
                    case 2 -> CastleSmallCorridorRightTurnPiece.createPiece(accessor, random, x, y, z, direction, 1);
                    case 3 -> CastleSmallCorridorLeftTurnPiece.createPiece(accessor, random, x, y, z, direction, 1);
                    case 4 -> CastleCorridorStairsPiece.createPiece(accessor, x, y, z, direction, 1);
                    case 5 -> CastleCorridorTBalconyPiece.createPiece(accessor, x, y, z, direction, 1);
                    default -> CastleStalkRoom.createPiece(accessor, x, y, z, direction, 1);
                };
                parent.addChildren(start, accessor, random);
                out.printf("%d %d %s %s", kind, mode, key(parent), direction.getName());
                printBox(out, parent.getBoundingBox());
                out.printf(" %d", children.size());
                int childIndex = 0;
                for (var child : children) {
                    if (!key(child).equals(kind != 5 || (bits >> childIndex & 1) == 1 ? "minecraft:nesc" : "minecraft:nebs"))
                        throw new AssertionError(key(child));
                    out.printf(" %s %s", key(child), child.getOrientation().getName());
                    printBox(out, child.getBoundingBox());
                    childIndex++;
                }
                out.println();
              }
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
