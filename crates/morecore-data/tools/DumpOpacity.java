// Run with the named Minecraft 1.21.11 JAR and its runtime dependencies:
// java -cp "$MINECRAFT_CLASSPATH" DumpOpacity.java > opacity.tsv
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.block.Block;

class DumpOpacity {
    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        for (var state : Block.BLOCK_STATE_REGISTRY) {
            System.out.printf("OPACITY\t%d\t%d\t%s\t%s%n",
                Block.getId(state), state.getLightBlock(),
                BuiltInRegistries.BLOCK.getKey(state.getBlock()), state);
        }
    }
}
