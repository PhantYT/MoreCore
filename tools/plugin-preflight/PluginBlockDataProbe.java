// Offline Java 1.21.11 reference. No plugin, server, or world is started.
import net.minecraft.SharedConstants;
import net.minecraft.commands.arguments.blocks.BlockStateParser;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.Bootstrap;

class PluginBlockDataProbe {
    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        for (String input : new String[] {
            "minecraft:stone", "minecraft:oak_door[half=upper,hinge=right,open=true,facing=west]",
            "minecraft:ladder[waterlogged=true,facing=east]",
            "minecraft:waxed_weathered_cut_copper_stairs[shape=inner_left,half=top,facing=south]",
            "minecraft:oak_sign[waterlogged=true,rotation=14]", "minecraft:water[level=7]"
        }) {
            var state = BlockStateParser.parseForBlock(BuiltInRegistries.BLOCK, input, false).blockState();
            System.out.printf("%s %s%n", input, BlockStateParser.serialize(state));
        }
    }
}
