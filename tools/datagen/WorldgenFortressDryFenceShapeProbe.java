import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.Collection;
import java.util.HashMap;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.Holder;
import net.minecraft.server.Bootstrap;
import net.minecraft.tags.BlockTags;
import net.minecraft.world.level.LevelAccessor;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.FenceBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.LegacyRandomSource;

final class WorldgenFortressDryFenceShapeProbe {
    private static final Direction[] NESW = {
        Direction.NORTH, Direction.EAST, Direction.SOUTH, Direction.WEST
    };

    private static BlockState fence(int bits) {
        return Blocks.NETHER_BRICK_FENCE.defaultBlockState()
            .setValue(FenceBlock.NORTH, (bits & 1) != 0)
            .setValue(FenceBlock.EAST, (bits & 2) != 0)
            .setValue(FenceBlock.SOUTH, (bits & 4) != 0)
            .setValue(FenceBlock.WEST, (bits & 8) != 0);
    }

    private static int bits(BlockState block) {
        if (!block.is(Blocks.NETHER_BRICK_FENCE) || block.getValue(FenceBlock.WATERLOGGED))
            throw new AssertionError(block);
        return (block.getValue(FenceBlock.NORTH) ? 1 : 0)
            + (block.getValue(FenceBlock.EAST) ? 2 : 0)
            + (block.getValue(FenceBlock.SOUTH) ? 4 : 0)
            + (block.getValue(FenceBlock.WEST) ? 8 : 0);
    }

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        // Vanilla data/minecraft/tags/block/fences.json contains nether_brick_fence;
        // it is absent from wooden_fences.json. Bind this one fact in the owned fixture.
        var bind = Holder.Reference.class.getDeclaredMethod("bindTags", Collection.class);
        bind.setAccessible(true);
        var holder = Blocks.NETHER_BRICK_FENCE.builtInRegistryHolder();
        var tags = new ArrayList<>(holder.tags().toList());
        if (!tags.contains(BlockTags.FENCES)) tags.add(BlockTags.FENCES);
        bind.invoke(holder, tags);
        if (!fence(0).is(BlockTags.FENCES) || fence(0).is(BlockTags.WOODEN_FENCES))
            throw new AssertionError("incorrect owned tag binding");

        var pos = new BlockPos(15, 47, 0);
        for (int layout = 0; layout < 81; layout++) {
            var samples = new HashMap<BlockPos, BlockState>();
            samples.put(pos.above(), Blocks.AIR.defaultBlockState());
            samples.put(pos.below(), Blocks.NETHER_BRICKS.defaultBlockState());
            int code = layout;
            for (int i = 0; i < NESW.length; i++) {
                samples.put(pos.relative(NESW[i]), switch (code % 3) {
                    case 0 -> Blocks.AIR.defaultBlockState();
                    case 1 -> Blocks.NETHER_BRICKS.defaultBlockState();
                    default -> fence((layout + i * 7) & 15);
                });
                code /= 3;
            }
            var random = new LegacyRandomSource(42);
            var reads = new ArrayList<BlockPos>();
            var level = (LevelAccessor) Proxy.newProxyInstance(LevelAccessor.class.getClassLoader(),
                new Class<?>[]{LevelAccessor.class}, (p,m,a) -> switch (m.getName()) {
                    case "getRandom" -> random;
                    case "getBlockState" -> {
                        var neighbour = ((BlockPos)a[0]).immutable();
                        reads.add(neighbour);
                        var state = samples.get(neighbour);
                        if (state == null) throw new AssertionError(neighbour);
                        yield state;
                    }
                    default -> throw new AssertionError(m);
                });
            for (int before : new int[]{0, 15}) {
                reads.clear();
                var shape = Block.updateFromNeighbourShapes(fence(before), level, pos);
                var order = List.of(pos.west(), pos.east(), pos.north(), pos.south(), pos.below(), pos.above());
                if (!reads.equals(order)) throw new AssertionError(reads);
                var air = Blocks.AIR.defaultBlockState();
                var bricks = Blocks.NETHER_BRICKS.defaultBlockState();
                if (Block.updateFromNeighbourShapes(air, level, pos) != air
                    || Block.updateFromNeighbourShapes(bricks, level, pos) != bricks)
                    throw new AssertionError("unexpected invariant block shape");
                System.out.printf("%d %d %d%n", layout, before, bits(shape));
            }
            if (random.nextInt() != new LegacyRandomSource(42).nextInt())
                throw new AssertionError("shape calculation consumed RNG");
        }
    }
}
