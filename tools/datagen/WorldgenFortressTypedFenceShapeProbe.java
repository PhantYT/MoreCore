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
import net.minecraft.world.level.block.StairBlock;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.levelgen.LegacyRandomSource;

final class WorldgenFortressTypedFenceShapeProbe {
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

        for (int axis = 0; axis < 6; axis++)
        for (int state = 3; state <= 8; state++)
        for (int background = 0; background < 3; background++) {
            int[] palette = new int[6];
            java.util.Arrays.fill(palette, background);
            palette[axis] = state;
            run(palette, 0);
            run(palette, 15);
        }
        // Mixed orientation + crop + solid layouts, not only single-face controls.
        for (int layout = 0; layout < 64; layout++) {
            int[] palette = { layout % 9, (layout / 3 + 3) % 9, (layout / 7 + 7) % 9,
                (layout * 5 + 2) % 9, (layout * 2 + 5) % 9, (layout * 7 + 8) % 9 };
            run(palette, 3);
            run(palette, 12);
        }
    }

    private static BlockState sample(int id) {
        return switch (id) {
            case 0 -> Blocks.AIR.defaultBlockState();
            case 1 -> Blocks.NETHER_BRICKS.defaultBlockState();
            case 2 -> fence(9);
            case 3, 4, 5, 6 -> Blocks.NETHER_BRICK_STAIRS.defaultBlockState().setValue(StairBlock.FACING, NESW[id - 3]);
            case 7 -> Blocks.SOUL_SAND.defaultBlockState();
            case 8 -> Blocks.NETHER_WART.defaultBlockState();
            default -> throw new AssertionError(id);
        };
    }

    private static void run(int[] palette, int before) {
        var pos = new BlockPos(15, 47, 0);
        var samples = new HashMap<BlockPos, BlockState>();
        for (int i = 0; i < NESW.length; i++) samples.put(pos.relative(NESW[i]), sample(palette[i]));
        samples.put(pos.below(), sample(palette[4]));
        samples.put(pos.above(), sample(palette[5]));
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
        var shape = Block.updateFromNeighbourShapes(fence(before), level, pos);
        if (!reads.equals(List.of(pos.west(), pos.east(), pos.north(), pos.south(), pos.below(), pos.above())))
            throw new AssertionError(reads);
        if (random.nextInt() != new LegacyRandomSource(42).nextInt())
            throw new AssertionError("shape calculation consumed RNG");
        System.out.printf("%d %d %d %d %d %d %d %d%n",
            palette[0],palette[1],palette[2],palette[3],palette[4],palette[5],before,bits(shape));
    }
}
