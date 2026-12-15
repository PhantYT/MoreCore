// Owned offline selector oracle, no world access or piece post-processing.
import java.lang.reflect.Field;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.levelgen.structure.StructurePiece;
import net.minecraft.world.level.levelgen.structure.StructurePieceAccessor;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressPieces.StartPiece;

final class WorldgenFortressCastleSelectionProbe {
    private static Field field(Class<?> owner, String name) throws Exception {
        var f = owner.getDeclaredField(name);
        f.setAccessible(true);
        return f;
    }

    public static void main(String[] args) throws Exception {
        if (args.length != 0) throw new AssertionError();
        var out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var bridge = StartPiece.class.getSuperclass().getSuperclass();
        var select = bridge.getDeclaredMethod("generatePiece", StartPiece.class, List.class,
            StructurePieceAccessor.class, RandomSource.class, int.class, int.class, int.class, Direction.class, int.class);
        select.setAccessible(true);
        var poolField = field(StartPiece.class, "availableCastlePieces");
        for (long seed : new long[]{0, 1, 915884948}) {
            for (int mode = 0; mode < 4; mode++) {
                var random = new LegacyRandomSource(seed);
                var start = new StartPiece(random, -12, 14);
                var pool = poolField.get(start);
                for (int step = 0; step < 48; step++) {
                    int depth = mode == 3 && step % 3 == 0 ? 31 : 30;
                    int y = mode == 3 && step % 3 == 1 ? 12 : 67;
                    var direction = new Direction[]{Direction.NORTH, Direction.SOUTH, Direction.WEST, Direction.EAST}[step % 4];
                    final int[] probes = {0};
                    final int control = mode;
                    var accessor = new StructurePieceAccessor() {
                        public void addPiece(StructurePiece p) { throw new AssertionError("selector unexpectedly adds"); }
                        public StructurePiece findCollisionPiece(BoundingBox b) {
                            probes[0]++;
                            return control == 2 || control == 1 && probes[0] == 1 ? start : null;
                        }
                    };
                    var selected = (StructurePiece) select.invoke(start, start, pool, accessor, random, -17, y, 29, direction, depth);
                    out.printf("%d %d %d %d %d %s %d", seed, mode, step, depth, y, direction.getName(), probes[0]);
                    if (selected == null) out.print(" -");
                    else {
                        String id = BuiltInRegistries.STRUCTURE_PIECE.getKey(selected.getType()).toString();
                        var b = selected.getBoundingBox();
                        int extra = switch (selected.getClass().getSimpleName()) {
                            case "CastleSmallCorridorRightTurnPiece", "CastleSmallCorridorLeftTurnPiece" ->
                                field(selected.getClass(), "isNeedingChest").getBoolean(selected) ? 1 : 0;
                            case "BridgeEndFiller" -> field(selected.getClass(), "selfSeed").getInt(selected);
                            default -> 0;
                        };
                        out.printf(" %s %d %d %d %d %d %d %d", id, b.minX(), b.minY(), b.minZ(), b.maxX(), b.maxY(), b.maxZ(), extra);
                    }
                    out.printf(" %d%n", random.nextInt());
                }
            }
        }
    }
}
