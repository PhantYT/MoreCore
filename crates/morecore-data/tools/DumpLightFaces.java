// Named Minecraft 1.21.11 JAR and runtime dependencies are required:
// java -cp "$MINECRAFT_CLASSPATH" DumpLightFaces.java > light-faces.tsv
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.lighting.LightEngine;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;

class DumpLightFaces {
    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var dirs = new Direction[] {
            Direction.DOWN, Direction.UP, Direction.NORTH,
            Direction.SOUTH, Direction.WEST, Direction.EAST
        };
        var classes = new ArrayList<VoxelShape[]>();
        var ids = new HashMap<List<String>, Integer>();
        int expected = 0;
        for (var state : Block.BLOCK_STATE_REGISTRY) {
            if (Block.getId(state) != expected++) throw new IllegalStateException("Non-canonical order");
            var faces = Arrays.stream(dirs).map(d -> LightEngine.getOcclusionShape(state, d))
                .toArray(VoxelShape[]::new);
            // Equal ordered box lists describe equal directional face geometry.
            var key = Arrays.stream(faces).map(s -> s.toAabbs().toString()).toList();
            int id = ids.computeIfAbsent(key, k -> {
                classes.add(faces);
                return classes.size() - 1;
            });
            if (id == 0 && Arrays.stream(faces).anyMatch(s -> !s.isEmpty())) {
                throw new IllegalStateException("Class zero must represent empty faces");
            }
            System.out.printf("FACE\t%d\t%d\t%s\t%s%n",
                Block.getId(state), id, BuiltInRegistries.BLOCK.getKey(state.getBlock()), state);
        }
        for (int d = 0; d < dirs.length; d++) {
            for (int a = 0; a < classes.size(); a++) {
                for (int b = 0; b < classes.size(); b++) {
                    var from = classes.get(a)[d];
                    var to = classes.get(b)[d ^ 1];
                    System.out.printf("PAIR\t%d\t%d\t%d\t%d%n",
                        d, a, b, Shapes.faceShapeOccludes(from, to) ? 1 : 0);
                }
            }
        }
    }
}
